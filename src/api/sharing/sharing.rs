use axum::{
    Extension,
    extract::{Path, State},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;
use validator::Validate;

use crate::{
    AppState,
    api::{auth::Claims, validated_json::ValidatedJson},
    application::sharing,
    domain::team::ShareTeamConfig,
    error::AppError,
};

use super::get::{RequiredFieldDTO, ShareLanguageDTO};

#[derive(Debug, Deserialize, Validate)]
pub struct CreateShareConfigRequest {
    #[validate(length(
        min = 1,
        max = 5000,
        message = "must be between 1 and 5,000 characters"
    ))]
    pub invite_text: String,
    /// Language the share link opens in. Missing means English.
    #[serde(default)]
    pub default_language: ShareLanguageDTO,
    pub require_email_verification: bool,
    pub default_needs_check: bool,
    /// Optional for older clients: missing means "what is required" (the former behaviour).
    #[validate(length(max = 4, message = "may be empty or contain at most 4 allowed fields"))]
    #[serde(default)]
    pub allowed_fields: Option<Vec<RequiredFieldDTO>>,
    #[validate(length(max = 4, message = "may be empty or contain at most 4 required fields"))]
    pub required_fields: Vec<RequiredFieldDTO>,
    #[validate(range(min = 1, max = 128, message = "must be between 1 and 128"))]
    pub max_teams: Option<u8>,
    pub registration_deadline: Option<DateTime<Utc>>,
    pub edit_deadline: Option<DateTime<Utc>>,
    #[validate(length(
        max = 4,
        message = "may be empty or contain at most 4 review trigger fields"
    ))]
    pub review_trigger_fields: Vec<RequiredFieldDTO>,
    pub notify_admin_on_review: bool,
    pub notify_admin_on_create: bool,
    pub notify_admin_on_cancel: bool,
    /// Who is responsible for the event. Shown to the guests (Art. 13 Abs. 1 lit. a GDPR).
    #[validate(length(min = 1, max = 200, message = "must be between 1 and 200 characters"))]
    pub organizer_name: String,
    #[validate(
        length(max = 254, message = "must be at most 254 characters"),
        email(message = "must be a valid email address")
    )]
    pub organizer_email: String,
    #[validate(length(max = 500, message = "must be at most 500 characters"))]
    pub organizer_address: Option<String>,
    /// Participation only for adults, to be confirmed at the registration.
    pub require_adult: bool,
}

impl CreateShareConfigRequest {
    pub fn to_domain(&self, time: &DateTime<Utc>) -> ShareTeamConfig {
        ShareTeamConfig {
            invite_text: self.invite_text.clone(),
            default_language: self.default_language.to_domain(),
            require_email_verification: self.require_email_verification,
            default_needs_check: self.default_needs_check,
            allowed_fields: self
                .allowed_fields
                .as_ref()
                .unwrap_or(&self.required_fields)
                .iter()
                .map(RequiredFieldDTO::to_domain)
                .collect(),
            required_fields: self
                .required_fields
                .iter()
                .map(RequiredFieldDTO::to_domain)
                .collect(),
            max_teams: self.max_teams,
            registration_deadline: self.registration_deadline,
            edit_deadline: self.edit_deadline,
            review_trigger_fields: self
                .review_trigger_fields
                .iter()
                .map(RequiredFieldDTO::to_domain)
                .collect(),
            notify_admin_on_review: self.notify_admin_on_review,
            notify_admin_on_cancel: self.notify_admin_on_cancel,
            notify_admin_on_create: self.notify_admin_on_create,
            organizer_name: self.organizer_name.trim().to_owned(),
            organizer_email: self.organizer_email.trim().to_owned(),
            organizer_address: self
                .organizer_address
                .as_deref()
                .map(str::trim)
                .filter(|address| !address.is_empty())
                .map(str::to_owned),
            require_adult: self.require_adult,
            created: *time,
        }
    }
}

/// Create a new team sharing configuration.
#[tracing::instrument(skip(claims, state, payload))]
pub(super) async fn create_share_config(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path(project_id): Path<Uuid>,
    ValidatedJson(payload): ValidatedJson<CreateShareConfigRequest>,
) -> Result<(), AppError> {
    let time = chrono::Utc::now();
    sharing::create(
        &mut state.db,
        &project_id,
        &claims.sub,
        &payload.to_domain(&time),
    )
    .await?;
    Ok(())
}

/// Update an existing team sharing configuration.
///
/// The existing config is fetched first so its stable ID is preserved.
#[tracing::instrument(skip(claims, state, payload))]
pub(super) async fn update_share_config(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path(project_id): Path<Uuid>,
    ValidatedJson(payload): ValidatedJson<CreateShareConfigRequest>,
) -> Result<(), AppError> {
    let time = chrono::Utc::now();
    sharing::update(
        &mut state.db,
        &project_id,
        &claims.sub,
        &payload.to_domain(&time),
    )
    .await?;
    Ok(())
}

/// Delete the team sharing configuration.
#[tracing::instrument(skip(claims, state))]
pub(super) async fn delete_share_config(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path(project_id): Path<Uuid>,
) -> Result<(), AppError> {
    sharing::delete(&mut state.db, &project_id, &claims.sub).await?;
    Ok(())
}
