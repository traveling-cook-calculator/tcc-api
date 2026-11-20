//! Use cases for the uploaded images of designs.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::application::design::{TeamAccess, authorize_team_view};
use crate::domain::design::{
    DesignImageData, DesignImageMeta, MAX_IMAGE_BYTES, MAX_PROJECT_IMAGE_BYTES,
    MAX_UPLOADS_PER_PROJECT,
};
use crate::error::AppError;
use crate::infrastructure::Database;
use crate::infrastructure::db::ProjectRepository;
use crate::infrastructure::db::design::DesignImageRepository;
use crate::infrastructure::image_codec::{self, ImageError};

const IMAGE_PROCESSING_TIMEOUT: Duration = Duration::from_secs(15);
/// How long an upload waits for a free decoding slot before it gets a 429.
const PERMIT_WAIT: Duration = Duration::from_secs(3);

fn map_image_error(err: ImageError) -> AppError {
    match err {
        ImageError::Empty => AppError::unprocessable("The image body is empty"),
        ImageError::TooLarge => AppError::payload_too_large(MAX_IMAGE_BYTES),
        ImageError::UnsupportedType => {
            AppError::unsupported_media_type("Only PNG, JPEG and WebP images are accepted")
        }
        ImageError::Animated => {
            AppError::unsupported_media_type("Animated images are not accepted")
        }
        ImageError::Dimensions => AppError::unprocessable(
            "The image is too large: at most 4096 pixels per side and 16 megapixels",
        ),
        ImageError::Corrupt => AppError::unprocessable("The image could not be decoded"),
        ImageError::EncodedTooLarge => AppError::unprocessable(format!(
            "The image is larger than {MAX_IMAGE_BYTES} bytes after re-encoding; please reduce it"
        )),
        ImageError::Internal => {
            AppError::internal_error(anyhow::anyhow!("image re-encoding failed"))
        }
    }
}

/// Decodes and re-encodes on the blocking pool. `jobs` bounds how many images
/// are processed at the same time on this instance (CPU and memory).
async fn process_image(
    jobs: &Arc<Semaphore>,
    body: Bytes,
) -> Result<image_codec::ProcessedImage, AppError> {
    // Backpressure: wait a moment for a free slot, then tell the client to come
    // back shortly (it retries on 429).
    let permit = tokio::time::timeout(PERMIT_WAIT, jobs.clone().acquire_owned())
        .await
        .map_err(|_| AppError::too_many_requests(2))?
        .map_err(|e| AppError::internal_error(e.into()))?;

    let job = tokio::task::spawn_blocking(move || {
        let _permit = permit; // released when decoding is done, not on timeout
        image_codec::process_upload(&body)
    });
    match tokio::time::timeout(IMAGE_PROCESSING_TIMEOUT, job).await {
        Err(_) => Err(AppError::unprocessable(
            "The image took too long to process",
        )),
        Ok(Err(e)) => Err(AppError::internal_error(anyhow::anyhow!(
            "image worker failed: {e}"
        ))),
        Ok(Ok(result)) => result.map_err(map_image_error),
    }
}

/// Stores an uploaded image. Idempotent: the same id with the same bytes
/// returns the stored metadata again; the same id with other bytes is
/// `DesignImageAlreadyExists` (409).
pub async fn upload(
    db: &mut Database,
    jobs: &Arc<Semaphore>,
    project_id: &Uuid,
    user_id: &str,
    image_id: &Uuid,
    body: Bytes,
) -> Result<DesignImageMeta, AppError> {
    // Ownership first: strangers must not make the server decode anything.
    {
        let mut conn = db.pool.acquire().await?;
        ProjectRepository
            .select(&mut *conn, project_id, user_id)
            .await?;
    }

    if body.len() > MAX_IMAGE_BYTES {
        return Err(AppError::payload_too_large(MAX_IMAGE_BYTES));
    }
    if body.is_empty() {
        return Err(map_image_error(ImageError::Empty));
    }
    // Idempotency is keyed on the hash of the bytes the client sent, not on the
    // re-encoded result (which may change when the codec library is updated).
    let source_sha256 = image_codec::sha256_hex(&body);

    // Cheap path: repeat of an earlier upload, nothing to decode.
    {
        let mut conn = db.pool.acquire().await?;
        if let Some(existing) = DesignImageRepository
            .find(&mut conn, project_id, image_id)
            .await?
        {
            return same_or_conflict(
                image_id,
                existing.source_sha256,
                &source_sha256,
                existing.meta,
            );
        }
    }

    let processed = process_image(jobs, body).await?;

    let mut tx = db.pool.begin().await?;
    ProjectRepository
        .lock_for_owner(&mut *tx, project_id, user_id)
        .await?;

    // Re-check under the project lock (a concurrent upload may have won).
    if let Some(existing) = DesignImageRepository
        .find(&mut tx, project_id, image_id)
        .await?
    {
        return same_or_conflict(
            image_id,
            existing.source_sha256,
            &source_sha256,
            existing.meta,
        );
    }

    let (count, total_bytes) = DesignImageRepository.usage(&mut tx, project_id).await?;
    if count as usize >= MAX_UPLOADS_PER_PROJECT {
        return Err(AppError::design_image_limit_reached(*project_id));
    }
    if total_bytes + processed.data.len() as i64 > MAX_PROJECT_IMAGE_BYTES {
        return Err(AppError::design_image_storage_limit_reached(*project_id));
    }

    DesignImageRepository
        .insert(&mut tx, project_id, image_id, &processed, &source_sha256)
        .await?;
    tx.commit().await?;

    Ok(DesignImageMeta {
        id: *image_id,
        content_type: processed.content_type.to_string(),
        width: processed.width as i32,
        height: processed.height as i32,
        bytes: processed.data.len() as i32,
        sha256: processed.sha256,
    })
}

fn same_or_conflict(
    image_id: &Uuid,
    stored_source_sha: String,
    new_source_sha: &str,
    meta: DesignImageMeta,
) -> Result<DesignImageMeta, AppError> {
    if stored_source_sha == new_source_sha {
        Ok(meta)
    } else {
        Err(AppError::design_image_already_exists(*image_id))
    }
}

pub async fn get(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
    image_id: &Uuid,
) -> Result<DesignImageData, AppError> {
    let mut conn = db.pool.acquire().await?;
    ProjectRepository
        .select(&mut *conn, project_id, user_id)
        .await?;
    DesignImageRepository
        .select_data(&mut conn, project_id, image_id)
        .await
}

pub async fn delete(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    image_id: &Uuid,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    ProjectRepository
        .lock_for_owner(&mut *tx, project_id, user_id)
        .await?;

    let deleted = DesignImageRepository
        .delete_unreferenced(&mut tx, project_id, std::slice::from_ref(image_id))
        .await?;
    if deleted == 0 {
        return if DesignImageRepository
            .exists(&mut tx, project_id, image_id)
            .await?
        {
            Err(AppError::design_image_in_use(*image_id))
        } else {
            Err(AppError::design_image_not_found(*image_id))
        };
    }
    tx.commit().await?;
    Ok(())
}

/// An image of the ACTIVE design, for a team (or the owner's preview).
pub async fn get_for_team(
    db: &Database,
    project_id: &Uuid,
    team_id: &Uuid,
    image_id: &Uuid,
    access: TeamAccess<'_>,
) -> Result<DesignImageData, AppError> {
    let mut conn = db.pool.acquire().await?;
    authorize_team_view(&mut conn, project_id, team_id, &access).await?;
    DesignImageRepository
        .select_data_of_active_design(&mut conn, project_id, image_id)
        .await
}
