use axum::{
    Extension,
    extract::{Path, State},
    http::HeaderMap,
    response::{IntoResponse, Json, Response},
};
use axum_extra::TypedHeader;
use chrono::{DateTime, Utc};
use headers::{Authorization, authorization::Bearer};
use reqwest::StatusCode;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{
    design::DesignDTO,
    response::{access_token, etag_for_revision, if_none_match_hit, json_response, not_modified},
};
use crate::{
    AppState,
    api::{
        auth::{ACCESS_TOKEN_HEADER, Claims},
        team::get_user_id,
    },
    application::design::{self, TeamAccess},
    domain::design::DesignMeta,
    error::AppError,
};

#[derive(Debug, Clone, Serialize)]
pub struct DesignSummaryDTO {
    pub id: Uuid,
    pub name: String,
    pub ratio: f64,
    pub revision: i64,
    pub updated_at: DateTime<Utc>,
    pub approx_bytes: i32,
}

#[derive(Debug, Serialize)]
pub struct DesignListDTO {
    /// The design that participants see, or null.
    pub active: Option<Uuid>,
    pub data: Vec<DesignSummaryDTO>,
}

impl IntoResponse for DesignListDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

impl DesignSummaryDTO {
    fn from_domain(meta: DesignMeta) -> Self {
        DesignSummaryDTO {
            id: meta.id,
            name: meta.name,
            ratio: meta.ratio,
            revision: meta.revision,
            updated_at: meta.updated_at,
            approx_bytes: meta.approx_bytes,
        }
    }
}

/// List the designs of a project (no design content, no image data).
#[tracing::instrument(skip(claims, state))]
pub(super) async fn list_designs(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
    Path(project_id): Path<Uuid>,
) -> Result<DesignListDTO, AppError> {
    let metas = design::get_list(&state.db, &project_id, &claims.sub).await?;
    let active = metas.iter().find(|m| m.is_active).map(|m| m.id);
    Ok(DesignListDTO {
        active,
        data: metas
            .into_iter()
            .map(DesignSummaryDTO::from_domain)
            .collect(),
    })
}

/// Get a complete design. The `ETag` is the revision that has to be sent as
/// `If-Match` when the design is replaced.
#[tracing::instrument(skip(claims, state, headers))]
pub(super) async fn get_design(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
    Path((project_id, design_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let details = design::get(&state.db, &project_id, &claims.sub, &design_id).await?;
    let etag = etag_for_revision(details.stored.revision);
    if if_none_match_hit(&headers, &etag) {
        return not_modified(&etag);
    }
    let dto = DesignDTO::from_domain(details.stored.design, &details.images);
    json_response(&dto, &etag)
}

/// The secret team token (header) or, for a preview, the owner's Bearer JWT.
pub(super) fn team_access<'a>(
    user_id: &'a Option<String>,
    headers: &'a HeaderMap,
) -> Result<TeamAccess<'a>, AppError> {
    if let Some(user_id) = user_id.as_deref() {
        Ok(TeamAccess::Owner(user_id))
    } else if let Some(token) = access_token(headers) {
        Ok(TeamAccess::Token(token))
    } else {
        Err(AppError::missing_header(ACCESS_TOKEN_HEADER.to_string()))
    }
}

/// Opaque validator derived from design id and revision. It reveals neither
/// the id nor the number of edits.
fn participant_etag(design_id: &Uuid, revision: i64) -> String {
    let digest = Sha256::digest(format!("{design_id}:{revision}").as_bytes());
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// Get the ACTIVE design as a participant sees it: the design and the image
/// metadata and nothing else (no design id, revision, timestamps or owner
/// data, no drafts).
///
/// Authentication: `x-access-token` of this team (never in the URL) or the
/// owner's Bearer JWT (preview). A canceled team gets no data, only 409.
#[tracing::instrument(skip(state, auth, headers))]
pub(super) async fn get_team_design(
    State(state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let user_id = get_user_id(&auth, &state.auth).await?;
    let access = team_access(&user_id, &headers)?;

    let details = design::get_active_for_team(&state.db, &project_id, &team_id, access).await?;
    let etag = participant_etag(&details.stored.design.id, details.stored.revision);
    if if_none_match_hit(&headers, &etag) {
        return not_modified(&etag);
    }
    let dto = DesignDTO::from_domain(details.stored.design, &details.images);
    json_response(&dto, &etag)
}
