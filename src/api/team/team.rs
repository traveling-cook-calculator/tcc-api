use axum::{
    Extension,
    extract::{Path, State},
    http::HeaderMap,
};
use axum_extra::TypedHeader;
use chrono::{DateTime, Utc};
use headers::{Authorization, authorization::Bearer};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::Validate;

use crate::{
    AppState,
    api::{
        auth::{ACCESS_TOKEN_HEADER, AuthUser, AuthenticatedUser, Claims, is_user_authenticated},
        common::AddressDTO,
        team::get::TeamStatusDTO,
        validated_json::ValidatedJson,
    },
    application::team,
    domain::team::{Team, TeamStatus},
    error::AppError,
};

use super::get_user_id;

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
pub struct TeamCreateDTO {
    #[validate(length(min = 1, max = 200, message = "must be between 1 and 200 characters"))]
    pub name: String,
    #[serde(rename = "userId")]
    pub user_id: Option<String>,
    pub access_token: Uuid,
    #[validate(nested)]
    pub address: AddressDTO,
    #[validate(email(message = "must be a valid email address"))]
    pub mail: Option<String>,
    #[validate(length(max = 50, message = "must be at most 50 characters"))]
    pub phone: Option<String>,
    #[validate(range(min = 1, max = 255, message = "must be between 1 and 255"))]
    pub members: Option<u32>,
    #[validate(length(max = 500, message = "must be at most 500 characters"))]
    pub diets: Option<String>,
    /// Name of the main contact person (a first name is enough). Empty: the team name is used.
    #[validate(length(max = 200, message = "must be at most 200 characters"))]
    #[serde(default)]
    pub contact_name: Option<String>,
    /// Version of the consent text the guest agreed to for the dietary information (Art. 9 Abs.
    /// 2 lit. a GDPR). Needed whenever `diets` is set; the server stores it with the time.
    #[validate(length(max = 40, message = "must be at most 40 characters"))]
    #[serde(default)]
    pub diets_consent_version: Option<String>,
    /// The guest confirms the age condition of the event (if the organiser set one).
    #[serde(default)]
    pub adult_confirmed: bool,
    /// Honeypot: a field that is invisible on the registration page. Only bots fill it.
    #[serde(default)]
    pub website: Option<String>,
}

impl TeamCreateDTO {
    pub fn to(&self, project_id: &Uuid, team_id: &Uuid, time: &DateTime<Utc>) -> Team {
        let address = self.address.to_domain();
        Team {
            id: *team_id,
            project_id: *project_id,
            created_by_user: self.user_id.clone(),
            name: self.name.clone(),
            created: *time,
            edited: *time,
            address,
            mail: self.mail.clone(),
            phone: self.phone.clone(),
            members: self.members,
            diets: self.diets.clone(),
            status: TeamStatus::Active, // possibly overridden in team::create()
            canceled_at: None,
            cancel_reason: None,
            access_token: self.access_token.to_string(), // set in team::create()
            email_verified_at: None,
            verification_resend_count: 0,
            last_route_hash: None,
            diets_consent_at: None,
            diets_consent_version: self.diets_consent_version.clone(),
            adult_confirmed_at: self.adult_confirmed.then_some(*time),
            contact_name: self
                .contact_name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned),
        }
    }

    #[allow(dead_code)]
    pub fn to_with_user(
        &self,
        project_id: &Uuid,
        team_id: &Uuid,
        created_by_user: &str,
        time: &DateTime<Utc>,
    ) -> Team {
        let mut team = self.to(project_id, team_id, time);
        team.created_by_user = Some(created_by_user.to_string());
        team
    }
}

impl AuthenticatedUser for TeamCreateDTO {
    fn user_id(&self) -> AuthUser {
        if let Some(user_id) = &self.user_id {
            AuthUser::Id(user_id.clone())
        } else {
            AuthUser::Anonymous
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
pub struct TeamUpdateDTO {
    #[validate(length(min = 1, max = 200, message = "must be between 1 and 200 characters"))]
    pub name: String,
    #[validate(nested)]
    pub address: AddressDTO,
    #[validate(email(message = "must be a valid email address"))]
    pub mail: Option<String>,
    #[validate(length(max = 50, message = "must be at most 50 characters"))]
    pub phone: Option<String>,
    #[validate(range(min = 1, max = 255, message = "must be between 1 and 255"))]
    pub members: Option<u32>,
    #[validate(length(max = 500, message = "must be at most 500 characters"))]
    pub diets: Option<String>,
    #[validate(length(max = 200, message = "must be at most 200 characters"))]
    #[serde(default)]
    pub contact_name: Option<String>,
    /// See `TeamCreateDTO::diets_consent_version`. Sent by a guest when he or she sets or changes
    /// the dietary information; the organiser's own edits need no consent record.
    #[validate(length(max = 40, message = "must be at most 40 characters"))]
    #[serde(default)]
    pub diets_consent_version: Option<String>,
    /// Set by the organiser only. A guest does not send it, and if it does it is ignored: a
    /// guest can never choose the status of a team.
    #[serde(default)]
    pub status: Option<TeamStatusDTO>,
}

impl TeamUpdateDTO {
    pub fn to_domain(
        &self,
        project_id: &Uuid,
        team_id: &Uuid,
        created_by_user: &str,
        time: &DateTime<Utc>,
    ) -> Team {
        let address = self.address.to_domain();
        Team {
            id: *team_id,
            project_id: *project_id,
            created_by_user: Some(created_by_user.to_string()),
            name: self.name.clone(),
            created: *time,
            edited: *time,
            address,
            mail: self.mail.clone(),
            phone: self.phone.clone(),
            members: self.members,
            diets: self.diets.clone(),
            status: self
                .status
                .as_ref()
                .map(TeamStatusDTO::to_domain)
                .unwrap_or(TeamStatus::Active),
            canceled_at: None,
            cancel_reason: None,
            access_token: String::new(),
            email_verified_at: None,
            verification_resend_count: 0,
            last_route_hash: None,
            diets_consent_at: None,
            diets_consent_version: self.diets_consent_version.clone(),
            adult_confirmed_at: None,
            contact_name: self
                .contact_name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned),
        }
    }
}

/// Create a team. Authentication is optional — public registrations via
/// share links are allowed. Returns the deeplink only if no email was
/// provided (see TeamCreateResponse).
#[tracing::instrument(skip(auth, state, payload))]
pub(super) async fn create_team(
    State(mut state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    ValidatedJson(payload): ValidatedJson<TeamCreateDTO>,
) -> Result<(), AppError> {
    let user_id = get_user_id(&auth, &state.auth).await?;
    is_user_authenticated(&payload, user_id.as_deref())?;
    // The token is chosen by the client. It is the only secret of a team, so
    // it must at least be a random (version 4) UUID: the nil UUID or a
    // time-based one would be guessable.
    if payload.access_token.get_version_num() != 4 {
        return Err(AppError::bad_request(
            "accessToken must be a random (version 4) UUID",
        ));
    }
    // A bot that filled the honeypot gets the answer of a success, but nothing is created.
    if user_id.is_none()
        && payload
            .website
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
    {
        tracing::warn!(project.id = %project_id, "registration rejected: honeypot filled");
        return Ok(());
    }
    let time = chrono::Utc::now();
    team::create(
        &mut state.db,
        user_id.as_ref().map(|s| s.as_str()),
        &payload.to(&project_id, &team_id, &time),
    )
    .await?;
    crate::telemetry::metrics::metrics().teams_created.add(
        1,
        &[opentelemetry::KeyValue::new(
            "actor",
            if user_id.is_some() {
                "admin"
            } else {
                "participant"
            },
        )],
    );
    Ok(())
}

/// Update a team. URL structure identical to all other team routes.
/// - Admin: `Authorization: Bearer <JWT>`
/// - Participant: `X-Access-Token: <token>`, must match project_id/
///   team_id in the path. Canceled team -> 409 (AppError::TeamCanceled).
#[tracing::instrument(skip(auth, state, headers, payload))]
pub(super) async fn update_team(
    State(mut state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
    ValidatedJson(payload): ValidatedJson<TeamUpdateDTO>,
) -> Result<(), AppError> {
    let time = chrono::Utc::now();
    if let Some(user_id) = get_user_id(&auth, &state.auth).await? {
        let mut payload = payload;
        if payload.status.is_none() {
            // Documented contract: an omitted status keeps the current one.
            let current = team::get(&state.db, &project_id, &user_id, &team_id).await?;
            payload.status = Some(TeamStatusDTO::from_domain(current.status));
        }
        team::update(
            &mut state.db,
            &user_id,
            &payload.to_domain(&project_id, &team_id, &user_id, &time),
        )
        .await
    } else {
        let access_token = headers
            .get(ACCESS_TOKEN_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| AppError::missing_header(ACCESS_TOKEN_HEADER.to_string()))?;

        team::update_by_token(
            &mut state.db,
            access_token,
            &payload.to_domain(&project_id, &team_id, "token-user", &time),
        )
        .await
    }
}

/// Delete a team (admin, JWT).
#[tracing::instrument(skip(claims, state))]
pub(super) async fn delete_team(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
) -> Result<(), AppError> {
    team::delete(&mut state.db, &project_id, &claims.sub, &team_id).await
}
