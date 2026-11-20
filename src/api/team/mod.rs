use axum::{
    Router,
    middleware::from_fn_with_state,
    routing::{delete, get, patch, post},
};
use axum_extra::TypedHeader;
use headers::{Authorization, authorization::Bearer};
use tower_governor::GovernorLayer;

use crate::{
    AppState,
    api::auth::{AuthState, USER_ROLE, require_permission},
    error::AppError,
};

mod audit_log;
mod get;
mod self_service;
mod team;

/// The stricter per-address limit of the routes that create a team, send or confirm a mail.
/// It comes on top of the general limit. (A macro, because the layer's type is unwieldy.)
macro_rules! strict {
    ($state:expr) => {
        GovernorLayer::new($state.strict_limit.clone())
            .error_handler(crate::rate_limit_response)
    };
}

pub fn routes(app_state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/project/{project_id}/teams",
            get(get::list_teams).layer(from_fn_with_state(
                app_state.clone(),
                require_permission(USER_ROLE),
            )),
        )
        .route(
            "/project/{project_id}/team/{team_id}",
            post(team::create_team).layer(strict!(app_state)),
        )
        .route("/project/{project_id}/team/{team_id}", get(get::get_team))
        .route(
            "/project/{project_id}/team/{team_id}",
            patch(team::update_team),
        )
        .route(
            "/project/{project_id}/team/{team_id}",
            delete(team::delete_team).layer(from_fn_with_state(
                app_state.clone(),
                require_permission(USER_ROLE),
            )),
        )
        .route(
            "/project/{project_id}/team/{team_id}/audit-log",
            get(audit_log::get_team_audit_log).layer(from_fn_with_state(
                app_state.clone(),
                require_permission(USER_ROLE),
            )),
        )
        .route(
            "/project/{project_id}/team/{team_id}/resend-verification",
            post(self_service::resend_verification).layer(strict!(app_state)),
        )
        .route(
            "/project/{project_id}/team/{team_id}/cancel",
            post(self_service::cancel_team).layer(strict!(app_state)),
        )
        .route(
            "/project/{project_id}/team/{team_id}/verify",
            post(self_service::verify_team_email).layer(strict!(app_state)),
        )
}

/// Shared by every dual-auth (admin JWT or participant token) handler:
/// resolves the acting user id from an optional bearer token.
///
/// * No `Authorization` header: `Ok(None)` (the caller may fall back to the
///   participant access token or to anonymous access).
/// * A valid bearer token that carries the `user` permission: `Ok(Some(sub))`.
/// * A bearer token that is present but invalid or expired: `Err` with
///   `AppError::AuthorizationError` (HTTP 401). It is never ignored silently.
/// * A valid bearer token without the `user` permission: `Err` with
///   `AppError::Forbidden` (HTTP 403). This mirrors `require_permission`, which
///   protects the routes that are not dual-auth.
pub(crate) async fn get_user_id(
    auth: &Option<TypedHeader<Authorization<Bearer>>>,
    auth_state: &AuthState,
) -> Result<Option<String>, AppError> {
    match auth {
        Some(header) => {
            let claims = auth_state
                .verify_token(header.token())
                .await
                .inspect_err(|e| {
                    crate::api::auth::reject(
                        crate::api::auth::AuthFailure::InvalidToken,
                        &format!("Token validation error: {e}"),
                    );
                })?;
            if !auth_state.has_permission(&claims, USER_ROLE) {
                crate::api::auth::reject(
                    crate::api::auth::AuthFailure::MissingPermission,
                    "Missing permission 'user'",
                );
                return Err(AppError::forbidden(format!(
                    "missing required permission '{USER_ROLE}'"
                )));
            }
            Ok(Some(claims.sub))
        }
        None => Ok(None),
    }
}
