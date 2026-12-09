use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use opentelemetry::KeyValue;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use tracing::{debug, warn};

use crate::{error::AppError, telemetry::metrics::metrics};

pub const USER_ROLE: &str = "user";
pub const ACCESS_TOKEN_HEADER: &str = "x-access-token";
/// The own key of a member of a team (see `application/person.rs`).
pub const PERSON_TOKEN_HEADER: &str = "x-person-token";

#[derive(Debug)]
#[allow(dead_code)]
pub enum AuthUser {
    Anonymous,
    #[allow(dead_code)]
    None,
    Id(String),
    #[allow(dead_code)]
    AnyOf(Vec<String>),
    AllOf(Vec<String>),
}

pub trait AuthenticatedUser {
    fn user_id(&self) -> AuthUser;
}

// ---------------------------------------------------------------------------
// JWT claim structures
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(untagged)]
pub enum Audience {
    Single(String),
    Multiple(Vec<String>),
}

impl Audience {
    #[allow(dead_code)]
    pub fn as_vec(&self) -> Vec<&str> {
        match self {
            Audience::Single(s) => vec![s.as_str()],
            Audience::Multiple(v) => v.iter().map(|s| s.as_str()).collect(),
        }
    }
}

/// Realm-wide roles sourced from `realm_access.roles`.
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct RealmAccess {
    #[serde(default)]
    pub roles: Vec<String>,
}

/// Client-specific roles sourced from `resource_access.<client_id>.roles`.
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct ClientAccess {
    #[serde(default)]
    pub roles: Vec<String>,
}

/// Keycloak access-token claims.
///
/// Unlike Auth0, Keycloak does **not** encode permissions as a flat
/// `permissions` array. Instead it uses:
///   - `realm_access.roles`              – realm-wide roles
///   - `resource_access.<client_id>.roles` – client-specific roles
///
/// Keycloak also includes standard OIDC fields such as `preferred_username`
/// and `email` directly in the access token.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Claims {
    pub sub: String,
    pub aud: Audience,
    pub iss: String,
    pub exp: usize,
    pub iat: usize,
    /// Realm-wide roles (e.g. `offline_access`, `uma_authorization`).
    #[serde(default)]
    pub realm_access: RealmAccess,
    /// Client-specific roles; key is the respective client ID.
    #[serde(default)]
    pub resource_access: HashMap<String, ClientAccess>,
    /// Space-separated OAuth2 scope string, e.g. `"openid profile email"`.
    #[serde(default)]
    pub scope: Option<String>,
    /// Username, mirrors `UserData` on the client side.
    pub preferred_username: Option<String>,
    pub email: Option<String>,
    /// Any additional claims (azp, session_state, …).
    #[serde(flatten)]
    pub other: HashMap<String, serde_json::Value>,
}

// ---------------------------------------------------------------------------
// JWKS structures
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Clone)]
pub struct JwksKey {
    pub kid: String,
    pub n: String,
    pub e: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Jwks {
    pub keys: Vec<JwksKey>,
}

// ---------------------------------------------------------------------------
// AuthState
// ---------------------------------------------------------------------------

/// Why a request was not authenticated. Used for the log and as the (small,
/// fixed) attribute of the `tcc.auth.failures` metric.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthFailure {
    MissingHeader,
    InvalidHeader,
    InvalidToken,
    MissingPermission,
}

impl AuthFailure {
    fn as_str(self) -> &'static str {
        match self {
            AuthFailure::MissingHeader => "missing_header",
            AuthFailure::InvalidHeader => "invalid_header",
            AuthFailure::InvalidToken => "invalid_token",
            AuthFailure::MissingPermission => "missing_permission",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            AuthFailure::MissingPermission => StatusCode::FORBIDDEN,
            _ => StatusCode::UNAUTHORIZED,
        }
    }
}

/// Keys that were fetched from the auth server and when.
#[derive(Debug)]
struct JwksCache {
    jwks: Jwks,
    last_attempt: Instant,
    last_success: Option<Instant>,
}

/// Minimum pause between two fetches triggered by an unknown key id. Without
/// it, a caller sending tokens with random `kid`s could make the service
/// hammer the auth server.
const MIN_REFETCH_INTERVAL: Duration = Duration::from_secs(30);
/// Fetching must not hang: without a timeout a stuck auth server would block
/// the startup / refresh task forever.
const JWKS_HTTP_TIMEOUT: Duration = Duration::from_secs(10);
/// The readiness check fails if the keys are older than this (the refresh
/// task has been failing for a long time).
const JWKS_MAX_AGE_FOR_READY: Duration = Duration::from_secs(3600);

/// Server-side authentication state for Keycloak. Cheap to clone; all clones
/// share the key cache.
#[derive(Clone)]
pub struct AuthState {
    pub keycloak_domain: String,
    pub keycloak_realm: String,
    pub keycloak_client_id: String,
    http: reqwest::Client,
    cache: Arc<RwLock<JwksCache>>,
}

impl std::fmt::Debug for AuthState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthState")
            .field("keycloak_domain", &self.keycloak_domain)
            .field("keycloak_realm", &self.keycloak_realm)
            .finish_non_exhaustive()
    }
}

impl AuthState {
    /// Creates a new `AuthState` and fetches the JWKS keys from Keycloak.
    pub async fn new(domain: &str, realm: &str, client_id: &str) -> Result<Self, AppError> {
        debug!(
            domain = domain,
            realm = realm,
            client_id = client_id,
            "Initializing Keycloak AuthState."
        );

        let http = reqwest::Client::builder()
            .timeout(JWKS_HTTP_TIMEOUT)
            .build()
            .map_err(|e| AppError::authorization_error(format!("HTTP client: {e}")))?;
        let jwks = Self::fetch_jwks(&http, domain, realm).await?;
        if jwks.keys.is_empty() {
            return Err(AppError::authorization_error(
                "Keycloak returned no JWKS keys".to_string(),
            ));
        }

        Ok(AuthState {
            keycloak_domain: domain.to_string(),
            keycloak_realm: realm.to_string(),
            keycloak_client_id: client_id.to_string(),
            http,
            cache: Arc::new(RwLock::new(JwksCache {
                jwks,
                last_attempt: Instant::now(),
                last_success: Some(Instant::now()),
            })),
        })
    }

    /// Constructs the Keycloak JWKS URL and fetches the public keys.
    async fn fetch_jwks(
        http: &reqwest::Client,
        domain: &str,
        realm: &str,
    ) -> Result<Jwks, AppError> {
        let jwks_url = format!("{}/realms/{}/protocol/openid-connect/certs", domain, realm);
        debug!(jwks_url = %jwks_url, "Fetching JWKS from Keycloak.");

        http.get(&jwks_url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| {
                AppError::authorization_error(format!("Error while requesting JWKS: {}", e))
            })?
            .json::<Jwks>()
            .await
            .map_err(|e| {
                AppError::authorization_error(format!("Error while parsing JWKS response: {}", e))
            })
    }

    /// Re-reads the signing keys. The keys of the auth server rotate; a copy
    /// that is only read at startup would reject every new token after a
    /// rotation until the service is restarted. On failure the old keys stay
    /// in use (a short outage of the auth server must not log everybody out).
    pub async fn refresh_jwks(&self) -> Result<(), AppError> {
        let result = Self::fetch_jwks(&self.http, &self.keycloak_domain, &self.keycloak_realm)
            .await
            .and_then(|jwks| {
                if jwks.keys.is_empty() {
                    Err(AppError::authorization_error(
                        "Keycloak returned no JWKS keys".to_string(),
                    ))
                } else {
                    Ok(jwks)
                }
            });

        let mut cache = self.cache.write().unwrap_or_else(|e| e.into_inner());
        cache.last_attempt = Instant::now();
        let outcome = match result {
            Ok(jwks) => {
                cache.jwks = jwks;
                cache.last_success = Some(Instant::now());
                "ok"
            }
            Err(e) => {
                warn!(event.name = "auth.jwks_refresh_failed", error = %e, "The signing keys could not be refreshed, keeping the old ones");
                "error"
            }
        };
        metrics()
            .jwks_refresh
            .add(1, &[KeyValue::new("outcome", outcome)]);
        if outcome == "ok" {
            Ok(())
        } else {
            Err(AppError::authorization_error(
                "JWKS refresh failed".to_string(),
            ))
        }
    }

    /// Background task: refresh every `interval` until `shutdown` fires.
    pub fn spawn_refresh(
        &self,
        interval: Duration,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) {
        let auth = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await; // the keys were just loaded at startup
            loop {
                tokio::select! {
                    _ = ticker.tick() => { let _ = auth.refresh_jwks().await; }
                    _ = shutdown.changed() => break,
                }
            }
        });
    }

    fn get_key(&self, kid: &str) -> Option<JwksKey> {
        let cache = self.cache.read().unwrap_or_else(|e| e.into_inner());
        cache.jwks.keys.iter().find(|key| key.kid == kid).cloned()
    }

    /// True if an unknown key id justifies fetching the keys again (rate
    /// limited, see `MIN_REFETCH_INTERVAL`).
    fn may_refetch(&self) -> bool {
        let cache = self.cache.read().unwrap_or_else(|e| e.into_inner());
        cache.last_attempt.elapsed() >= MIN_REFETCH_INTERVAL
    }

    /// Verifies a Bearer token and returns the extracted claims on success.
    ///
    /// Async because an unknown key id triggers one (rate limited) refresh:
    /// that covers a key rotation between two scheduled refreshes.
    pub async fn verify_token(&self, token: &str) -> Result<Claims, AppError> {
        debug!("Verifying Keycloak token.");

        let header = decode_header(token).map_err(|e| {
            AppError::authorization_error(format!("Error while decoding header: {}", e))
        })?;

        let kid = header
            .kid
            .ok_or_else(|| AppError::authorization_error("Token has no key id".to_string()))?;

        let key = match self.get_key(&kid) {
            Some(key) => key,
            None if self.may_refetch() => {
                let _ = self.refresh_jwks().await;
                self.get_key(&kid).ok_or_else(|| {
                    AppError::authorization_error(format!("Kid '{}' not found in JWKS", kid))
                })?
            }
            None => {
                return Err(AppError::authorization_error(format!(
                    "Kid '{}' not found in JWKS",
                    kid
                )));
            }
        };

        self.verify_with_key(token, &key)
    }

    fn verify_with_key(&self, token: &str, key: &JwksKey) -> Result<Claims, AppError> {
        let decoding_key = DecodingKey::from_rsa_components(&key.n, &key.e).map_err(|e| {
            AppError::authorization_error(format!("Error while building decoding key: {}", e))
        })?;

        let issuer = format!("{}/realms/{}", self.keycloak_domain, self.keycloak_realm,);

        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[&self.keycloak_client_id]);
        validation.set_issuer(&[&issuer]);
        validation.set_required_spec_claims(&["exp", "sub", "iss", "aud"]);
        validation.validate_nbf = true;
        validation.leeway = 30;

        let token_data = decode::<Claims>(token, &decoding_key, &validation).map_err(|e| {
            AppError::authorization_error(format!(
                "Error while validating token and extracting claims: {}",
                e
            ))
        })?;

        // Only access tokens may be used against the API. Keycloak marks ID
        // and refresh tokens with another `typ`.
        let typ = token_data.claims.other.get("typ").and_then(|v| v.as_str());
        if typ.is_some_and(|t| !t.eq_ignore_ascii_case("Bearer")) {
            return Err(AppError::authorization_error(format!(
                "Token type '{}' is not an access token",
                typ.unwrap_or_default()
            )));
        }

        debug!(
            user = %token_data.claims.sub,
            "Keycloak token verified successfully, claims extracted."
        );
        Ok(token_data.claims)
    }

    /// Readiness: do we hold usable keys that are not stale? Answered from
    /// the cache. (It used to call the auth server on every probe, which let
    /// anybody on the internet generate load on it through `/health`.)
    pub fn health_check(&self) -> Result<(), AppError> {
        let cache = self.cache.read().unwrap_or_else(|e| e.into_inner());
        match cache.last_success {
            Some(at) if at.elapsed() < JWKS_MAX_AGE_FOR_READY && !cache.jwks.keys.is_empty() => {
                Ok(())
            }
            _ => Err(AppError::authorization_error(
                "No fresh signing keys of the auth server".to_string(),
            )),
        }
    }

    /// Checks whether the given claims contain a specific permission.
    pub fn has_permission(&self, claims: &Claims, required_permission: &str) -> bool {
        debug!(
            user = %claims.sub,
            required_permission = required_permission,
            "Checking Keycloak permissions for user."
        );

        if let Some(client_access) = claims.resource_access.get(&self.keycloak_client_id) {
            if client_access.roles.iter().any(|r| r == required_permission) {
                return true;
            }
        }

        if claims
            .realm_access
            .roles
            .iter()
            .any(|r| r == required_permission)
        {
            return true;
        }

        if let Some(scope) = &claims.scope {
            if scope.split_whitespace().any(|s| s == required_permission) {
                return true;
            }
        }

        false
    }
}

// ---------------------------------------------------------------------------
// Axum middleware
// ---------------------------------------------------------------------------

/// One place that records a rejected authentication: security event in the
/// log (never the token), counter with a fixed reason, and the status code.
pub(crate) fn reject(reason: AuthFailure, detail: &str) -> StatusCode {
    warn!(
        event.name = "auth.rejected",
        security = true,
        auth.failure = reason.as_str(),
        "{}",
        detail
    );
    metrics()
        .auth_failures
        .add(1, &[KeyValue::new("reason", reason.as_str())]);
    reason.status()
}

/// Middleware factory that requires a specific permission string.
#[allow(clippy::type_complexity)]
pub fn require_permission(
    permission: &'static str,
) -> impl Fn(
    State<crate::AppState>,
    Request,
    Next,
)
    -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Response, StatusCode>> + Send>>
+ Clone {
    move |State(state): State<crate::AppState>, mut request: Request, next: Next| {
        debug!(
            required_permission = permission,
            "Executing Keycloak permission check middleware."
        );
        Box::pin(async move {
            let auth_header = request
                .headers()
                .get("authorization")
                .and_then(|header| header.to_str().ok())
                .ok_or_else(|| {
                    reject(AuthFailure::MissingHeader, "Missing authorization header")
                })?;

            let token = auth_header.strip_prefix("Bearer ").ok_or_else(|| {
                reject(
                    AuthFailure::InvalidHeader,
                    "Invalid authorization header format",
                )
            })?;

            let claims = match state.auth.verify_token(token).await {
                Ok(claims) => claims,
                Err(e) => {
                    // The reason is logged, the token never is.
                    return Err(reject(
                        AuthFailure::InvalidToken,
                        &format!("Token validation error: {}", e),
                    ));
                }
            };

            if !state.auth.has_permission(&claims, permission) {
                return Err(reject(
                    AuthFailure::MissingPermission,
                    &format!(
                        "Missing permission '{}' for user {}",
                        permission, claims.sub
                    ),
                ));
            }

            request.extensions_mut().insert(claims);
            debug!("Permission check passed, proceeding to next middleware/handler.");
            Ok(next.run(request).await)
        })
    }
}

// ---------------------------------------------------------------------------
// Resource owner check
// ---------------------------------------------------------------------------

pub fn is_user_authenticated<T: AuthenticatedUser>(
    user: &T,
    c_user_id: Option<&str>,
) -> Result<(), AppError> {
    let auth_user = user.user_id();
    debug!(
        auth_user = ?auth_user,
        c_user_id = ?c_user_id,
        "Checking if user is authenticated."
    );
    match &auth_user {
        AuthUser::Anonymous => Ok(()),
        AuthUser::None => Err(AppError::Unauthorized(
            c_user_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "NONE".to_string()),
            "No user in resource".to_string(),
        )),
        AuthUser::Id(id) => {
            if let Some(c_user_id) = c_user_id {
                if c_user_id == *id {
                    return Ok(());
                }
            }
            Err(AppError::Unauthorized(
                c_user_id
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "NONE".to_string()),
                "User ID does not match required ID".to_string(),
            ))
        }
        AuthUser::AnyOf(ids) => ids
            .iter()
            .any(|id| {
                if let Some(c_user_id) = c_user_id {
                    c_user_id == *id
                } else {
                    false
                }
            })
            .then_some(())
            .ok_or_else(|| {
                AppError::Unauthorized(
                    c_user_id
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| "NONE".to_string()),
                    "User ID does not match any of the required IDs".to_string(),
                )
            }),
        AuthUser::AllOf(items) => items
            .iter()
            .all(|id| {
                if let Some(c_user_id) = c_user_id {
                    c_user_id == *id
                } else {
                    false
                }
            })
            .then_some(())
            .ok_or_else(|| {
                AppError::Unauthorized(
                    c_user_id
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| "NONE".to_string()),
                    "User ID does not match all of the required IDs".to_string(),
                )
            }),
    }
}
