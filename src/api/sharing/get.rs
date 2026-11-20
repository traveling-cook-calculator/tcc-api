use axum::{
    Extension,
    extract::{Path, State},
    response::{IntoResponse, Json, Response},
};
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    AppState,
    api::auth::Claims,
    application::sharing,
    domain::team::{RequiredField, ShareTeamConfig},
    error::AppError,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequiredFieldDTO {
    Mail,
    Phone,
    Members,
    Diets,
}

impl RequiredFieldDTO {
    pub(super) fn from_domain(field: RequiredField) -> Self {
        match field {
            RequiredField::Mail => RequiredFieldDTO::Mail,
            RequiredField::Phone => RequiredFieldDTO::Phone,
            RequiredField::Members => RequiredFieldDTO::Members,
            RequiredField::Diets => RequiredFieldDTO::Diets,
        }
    }

    pub(super) fn to_domain(&self) -> RequiredField {
        match self {
            RequiredFieldDTO::Mail => RequiredField::Mail,
            RequiredFieldDTO::Phone => RequiredField::Phone,
            RequiredFieldDTO::Members => RequiredField::Members,
            RequiredFieldDTO::Diets => RequiredField::Diets,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareTeamConfigDTO {
    pub invite_text: String,
    pub require_email_verification: bool,
    pub default_needs_check: bool,
    /// What a guest may enter at all (name and address are always asked).
    pub allowed_fields: Vec<RequiredFieldDTO>,
    /// What a guest has to enter (subset of `allowed_fields`).
    pub required_fields: Vec<RequiredFieldDTO>,
    pub max_teams: Option<u8>,
    pub registration_deadline: Option<DateTime<Utc>>,
    pub edit_deadline: Option<DateTime<Utc>>,
    /// What puts a team into review when a guest changes it (subset of `allowed_fields`).
    pub review_trigger_fields: Vec<RequiredFieldDTO>,
    pub notify_admin_on_review: bool,
    pub notify_admin_on_create: bool,
    pub notify_admin_on_cancel: bool,
    pub created: DateTime<Utc>,
}

impl IntoResponse for ShareTeamConfigDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

impl ShareTeamConfigDTO {
    pub fn from_domain(config: ShareTeamConfig) -> Self {
        ShareTeamConfigDTO {
            invite_text: config.invite_text,
            require_email_verification: config.require_email_verification,
            default_needs_check: config.default_needs_check,
            allowed_fields: config
                .allowed_fields
                .into_iter()
                .map(RequiredFieldDTO::from_domain)
                .collect(),
            required_fields: config
                .required_fields
                .into_iter()
                .map(RequiredFieldDTO::from_domain)
                .collect(),
            max_teams: config.max_teams,
            registration_deadline: config.registration_deadline,
            edit_deadline: config.edit_deadline,
            review_trigger_fields: config
                .review_trigger_fields
                .into_iter()
                .map(RequiredFieldDTO::from_domain)
                .collect(),
            notify_admin_on_review: config.notify_admin_on_review,
            notify_admin_on_cancel: config.notify_admin_on_cancel,
            notify_admin_on_create: config.notify_admin_on_create,
            created: config.created,
        }
    }
}

#[derive(Debug, Serialize)]
#[allow(dead_code)]
pub struct ShareConfigResponseDTO {
    #[serde(flatten)]
    pub config: ShareTeamConfigDTO,
    pub share_url: String,
    pub registration_count: Option<u32>,
}

impl IntoResponse for ShareConfigResponseDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

/// Get the team sharing configuration.
#[tracing::instrument(skip(claims, state))]
pub(super) async fn get_share_config(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
    Path(project_id): Path<Uuid>,
) -> Result<ShareTeamConfigDTO, AppError> {
    Ok(ShareTeamConfigDTO::from_domain(
        sharing::get_by_id(&state.db, &project_id, &claims.sub).await?,
    ))
}

/// Public subset of the share configuration for the registration page and the
/// team page (the participant's personal link).
///
/// Everything a participant is shown anyway is included (registration form,
/// deadlines, "your registration is reviewed" notices). Deliberately **not**
/// included: the `notify_admin_*` flags, which only describe how the organiser
/// is informed.
#[derive(Debug, Serialize)]
pub struct PublicShareConfigDTO {
    pub project_name: String,
    pub invite_text: String,
    pub require_email_verification: bool,
    pub default_needs_check: bool,
    pub allowed_fields: Vec<RequiredFieldDTO>,
    pub required_fields: Vec<RequiredFieldDTO>,
    pub max_teams: Option<u8>,
    pub registration_deadline: Option<DateTime<Utc>>,
    pub edit_deadline: Option<DateTime<Utc>>,
    pub review_trigger_fields: Vec<RequiredFieldDTO>,
    /// `max_teams` is reached: no new registration is possible. The number of registrations
    /// itself is not public.
    pub registration_full: bool,
    /// The organiser has chosen a design, so teams may see their plan.
    pub plan_published: bool,
    pub created: DateTime<Utc>,
}

impl IntoResponse for PublicShareConfigDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

/// Get the registration settings of a project **without authentication**
/// (the page behind the share link).
#[tracing::instrument(skip(state))]
pub(super) async fn get_public_share_config(
    State(state): State<AppState>,
    Path(project_id): Path<Uuid>,
) -> Result<PublicShareConfigDTO, AppError> {
    let public = sharing::get_public(&state.db, &project_id).await?;
    let config = public.config;
    let fields = |list: Vec<RequiredField>| -> Vec<RequiredFieldDTO> {
        list.into_iter().map(RequiredFieldDTO::from_domain).collect()
    };
    Ok(PublicShareConfigDTO {
        project_name: public.project_name,
        invite_text: config.invite_text,
        require_email_verification: config.require_email_verification,
        default_needs_check: config.default_needs_check,
        allowed_fields: fields(config.allowed_fields),
        required_fields: fields(config.required_fields),
        max_teams: config.max_teams,
        registration_deadline: config.registration_deadline,
        edit_deadline: config.edit_deadline,
        review_trigger_fields: fields(config.review_trigger_fields),
        registration_full: public.registration_full,
        plan_published: public.plan_published,
        created: config.created,
    })
}
