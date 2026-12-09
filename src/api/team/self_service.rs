use axum::{
    extract::{Path, State},
    http::HeaderMap,
};
use axum_extra::TypedHeader;
use headers::{Authorization, authorization::Bearer};
use serde::Deserialize;
use uuid::Uuid;
use validator::Validate;

use crate::{
    AppState,
    api::{auth::ACCESS_TOKEN_HEADER, validated_json::ValidatedJson},
    application::team,
    error::AppError,
};

use super::get_user_id;

/// Unified resend endpoint with a fixed URL structure. `team_id` always
/// lives in the path. The role is distinguished via headers:
/// - Admin: `Authorization: Bearer <JWT>` (no limit)
/// - Participant: `X-Access-Token: <token>`, must match the team_id in the
///   path (max. 3 attempts)
#[tracing::instrument(skip(auth, state, headers))]
pub(super) async fn resend_verification(
    State(mut state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<(), AppError> {
    let user_id_opt = get_user_id(&auth, &state.auth).await?;

    let access_token_opt = headers
        .get(ACCESS_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok());

    team::request_verification_resend(
        &mut state.db,
        &project_id,
        &team_id,
        access_token_opt,
        user_id_opt.as_ref().map(|s| s.as_str()),
    )
    .await
}

/// Self-service: cancel the team and delete its personal data (the same action, there is no
/// difference between canceling and deleting). Participant-only, possible at any time, notifies
/// the admin if enabled. The organiser keeps the team name, his notes and the fact of the
/// cancellation; mail, phone, address, members and diets are deleted at once.
#[tracing::instrument(skip(state, headers))]
pub(super) async fn cancel_team(
    State(mut state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<(), AppError> {
    let access_token = headers
        .get(ACCESS_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::missing_header(ACCESS_TOKEN_HEADER.to_string()))?;

    team::cancel_by_token(&mut state.db, access_token, &project_id, &team_id).await
}

#[derive(Debug, Deserialize, Validate)]
pub struct VerifyEmailRequest {
    /// The secret from the link in the invitation mail.
    #[validate(length(min = 1, max = 100, message = "must be between 1 and 100 characters"))]
    pub secret: String,
}

/// Self-service: confirm the email address. Needs the team's access token (header) AND the
/// secret from the mail link (body): the team link the guest keeps is not enough. Deliberately
/// POST instead of GET (mail-scanner prefetching concern).
#[tracing::instrument(skip(state, headers, payload))]
pub(super) async fn verify_team_email(
    State(mut state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ValidatedJson(payload): ValidatedJson<VerifyEmailRequest>,
) -> Result<(), AppError> {
    let access_token = headers
        .get(ACCESS_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::missing_header(ACCESS_TOKEN_HEADER.to_string()))?;

    team::verify_email(
        &mut state.db,
        &project_id,
        &team_id,
        access_token,
        &payload.secret,
    )
    .await
}
