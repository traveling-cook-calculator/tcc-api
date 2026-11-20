use axum::{
    Extension,
    body::Bytes,
    extract::{Path, State, rejection::BytesRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Json, Response},
};
use axum_extra::TypedHeader;
use headers::{Authorization, authorization::Bearer};
use serde::Serialize;
use uuid::Uuid;

use super::{get::team_access, response::image_response};
use crate::{
    AppState,
    api::{auth::Claims, team::get_user_id},
    application::design_image,
    domain::design::{DesignImageMeta, MAX_IMAGE_BYTES},
    error::AppError,
};

#[derive(Debug, Clone, Serialize)]
pub struct DesignImageMetaDTO {
    pub id: Uuid,
    /// `image/png` or `image/jpeg`.
    pub content_type: String,
    pub width: i32,
    pub height: i32,
    /// Size of the stored, re-encoded image.
    pub bytes: i32,
    /// Hex SHA-256 of the stored, re-encoded bytes.
    pub sha256: String,
}

impl DesignImageMetaDTO {
    fn from_domain(meta: DesignImageMeta) -> Self {
        DesignImageMetaDTO {
            id: meta.id,
            content_type: meta.content_type,
            width: meta.width,
            height: meta.height,
            bytes: meta.bytes,
            sha256: meta.sha256,
        }
    }
}

impl IntoResponse for DesignImageMetaDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

/// Upload an image (raw body). The client chooses the id. The type is
/// determined from the bytes only (`Content-Type` and file name are ignored)
/// and the image is re-encoded. Repeating the same upload returns the same
/// answer; the same id with other bytes -> 409.
#[tracing::instrument(skip(claims, state, body))]
pub(super) async fn upload_design_image(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path((project_id, image_id)): Path<(Uuid, Uuid)>,
    body: Result<Bytes, BytesRejection>,
) -> Result<DesignImageMetaDTO, AppError> {
    let body = body.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            AppError::payload_too_large(MAX_IMAGE_BYTES)
        } else {
            AppError::bad_request("The request body could not be read")
        }
    })?;
    state.design_limits.check_upload(&project_id, &claims.sub)?;

    let jobs = state.design_limits.image_jobs().clone();
    let meta = design_image::upload(
        &mut state.db,
        &jobs,
        &project_id,
        &claims.sub,
        &image_id,
        body,
    )
    .await?;
    Ok(DesignImageMetaDTO::from_domain(meta))
}

/// Get an image of the project (the re-encoded bytes).
#[tracing::instrument(skip(claims, state))]
pub(super) async fn get_design_image(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
    Path((project_id, image_id)): Path<(Uuid, Uuid)>,
) -> Result<Response, AppError> {
    let image = design_image::get(&state.db, &project_id, &claims.sub, &image_id).await?;
    image_response(image)
}

/// Delete an image that no design references (409 otherwise).
#[tracing::instrument(skip(claims, state))]
pub(super) async fn delete_design_image(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path((project_id, image_id)): Path<(Uuid, Uuid)>,
) -> Result<(), AppError> {
    state.design_limits.check_write(&project_id, &claims.sub)?;
    design_image::delete(&mut state.db, &project_id, &claims.sub, &image_id).await
}

/// Get an image of the ACTIVE design as a participant (same authentication
/// and rules as `get_team_design`).
#[tracing::instrument(skip(state, auth, headers))]
pub(super) async fn get_team_design_image(
    State(state): State<AppState>,
    Path((project_id, team_id, image_id)): Path<(Uuid, Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let user_id = get_user_id(&auth, &state.auth).await?;
    let access = team_access(&user_id, &headers)?;

    let image =
        design_image::get_for_team(&state.db, &project_id, &team_id, &image_id, access).await?;
    image_response(image)
}
