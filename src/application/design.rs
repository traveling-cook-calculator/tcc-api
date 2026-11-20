//! Use cases for schedule designs.
//!
//! Rules that hold everywhere in this module:
//! * Every resource is looked up *together with* its project, so a foreign
//!   design UUID is indistinguishable from a missing one (no IDOR, no
//!   enumeration).
//! * All writes of a project run in one transaction that first takes the
//!   project lock. That serializes writers and makes quota checks race free.
//! * Nothing from the design is ever logged, only ids.

use uuid::Uuid;

use crate::domain::design::{
    Design, DesignImageMeta, DesignMeta, MAX_DESIGNS_PER_PROJECT, StoredDesign,
};
use crate::domain::team::TeamStatus;
use crate::error::AppError;
use crate::infrastructure::Database;
use crate::infrastructure::db::ProjectRepository;
use crate::infrastructure::db::design::{DesignImageRepository, DesignRepository};
use crate::infrastructure::db::team::TeamRepository;

/// Unreferenced uploads are deleted after this many hours.
pub const ORPHAN_IMAGE_MAX_AGE_HOURS: i32 = 24;
/// Advisory lock id of the garbage collector (one instance at a time).
const GC_LOCK_ID: i64 = 7_270_001;

/// A design with the read-only metadata of its uploaded images.
pub struct DesignDetails {
    pub stored: StoredDesign,
    pub images: Vec<DesignImageMeta>,
}

/// Every uploaded image the design refers to must exist in THIS project. The
/// images stay locked (shared) until the transaction ends.
async fn check_upload_refs(
    conn: &mut sqlx::PgConnection,
    design: &Design,
) -> Result<Vec<Uuid>, AppError> {
    let ids = design.upload_ids();
    let found = DesignImageRepository
        .lock_existing(conn, &design.project_id, &ids)
        .await?;
    if found != ids.len() {
        return Err(AppError::unprocessable(
            "images: an uploaded image does not exist in this project",
        ));
    }
    Ok(ids)
}

pub async fn get_list(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<Vec<DesignMeta>, AppError> {
    let mut conn = db.pool.acquire().await?;
    ProjectRepository
        .select(&mut *conn, project_id, user_id)
        .await?;
    DesignRepository.select_list(&mut conn, project_id).await
}

pub async fn create(db: &mut Database, user_id: &str, data: &Design) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    // Locks the project row (and checks ownership) before counting, so that
    // concurrent creations are serialized and the limit cannot be exceeded.
    ProjectRepository
        .lock_for_owner(&mut *tx, &data.project_id, user_id)
        .await?;
    if DesignRepository.count(&mut tx, &data.project_id).await? as usize >= MAX_DESIGNS_PER_PROJECT
    {
        return Err(AppError::design_limit_reached(data.project_id));
    }
    let upload_ids = check_upload_refs(&mut tx, data).await?;

    DesignRepository.insert(&mut tx, data).await?;
    DesignRepository
        .replace_image_refs(&mut tx, &data.project_id, &data.id, &upload_ids)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn get(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
    design_id: &Uuid,
) -> Result<DesignDetails, AppError> {
    let mut conn = db.pool.acquire().await?;
    ProjectRepository
        .select(&mut *conn, project_id, user_id)
        .await?;
    let stored = DesignRepository
        .select(&mut conn, project_id, design_id)
        .await?;
    let images = DesignImageRepository
        .select_metas(&mut conn, project_id, &stored.design.upload_ids())
        .await?;
    Ok(DesignDetails { stored, images })
}

/// Replaces the design if its revision is still `expected_revision`. Returns
/// the new revision.
pub async fn update(
    db: &mut Database,
    user_id: &str,
    data: &Design,
    expected_revision: i64,
) -> Result<i64, AppError> {
    let mut tx = db.pool.begin().await?;
    ProjectRepository
        .lock_for_owner(&mut *tx, &data.project_id, user_id)
        .await?;

    let current = DesignRepository
        .select_revision_for_update(&mut tx, &data.project_id, &data.id)
        .await?;
    if current != expected_revision {
        return Err(AppError::precondition_failed());
    }

    let upload_ids = check_upload_refs(&mut tx, data).await?;
    let revision = DesignRepository.update(&mut tx, data).await?;
    let removed = DesignRepository
        .replace_image_refs(&mut tx, &data.project_id, &data.id, &upload_ids)
        .await?;
    // Images that this design no longer uses and no other design uses are
    // deleted right away.
    DesignImageRepository
        .delete_unreferenced(&mut tx, &data.project_id, &removed)
        .await?;
    tx.commit().await?;
    Ok(revision)
}

pub async fn delete(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    design_id: &Uuid,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    ProjectRepository
        .lock_for_owner(&mut *tx, project_id, user_id)
        .await?;

    let referenced = DesignRepository
        .delete(&mut tx, project_id, design_id)
        .await?;
    DesignImageRepository
        .delete_unreferenced(&mut tx, project_id, &referenced)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Sets (or, with `None`, clears) the active design of the project.
pub async fn set_active(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    design_id: Option<Uuid>,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    ProjectRepository
        .lock_for_owner(&mut *tx, project_id, user_id)
        .await?;

    if let Some(id) = &design_id {
        DesignRepository
            .select_revision_for_update(&mut tx, project_id, id)
            .await?;
    }
    DesignRepository
        .set_active(&mut tx, project_id, design_id.as_ref())
        .await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Participants (read only)
// ---------------------------------------------------------------------------

/// How a request for a team's view proved that it may read.
pub enum TeamAccess<'a> {
    /// The project owner previewing what participants see (Bearer JWT).
    Owner(&'a str),
    /// A participant with the secret team token (`x-access-token`).
    Token(&'a str),
}

pub(crate) async fn authorize_team_view(
    conn: &mut sqlx::PgConnection,
    project_id: &Uuid,
    team_id: &Uuid,
    access: &TeamAccess<'_>,
) -> Result<(), AppError> {
    match access {
        TeamAccess::Owner(user_id) => {
            TeamRepository
                .select(&mut *conn, team_id, project_id, user_id)
                .await?;
        }
        TeamAccess::Token(token) => {
            let team = TeamRepository
                .select_by_token(&mut *conn, project_id, team_id, token)
                .await?;
            // A canceled team gets no data any more, only this information.
            if team.status == TeamStatus::Canceled {
                return Err(AppError::team_canceled_no_data());
            }
        }
    }
    Ok(())
}

/// The ACTIVE design of the project as a team (or the owner, for a preview)
/// may see it.
pub async fn get_active_for_team(
    db: &Database,
    project_id: &Uuid,
    team_id: &Uuid,
    access: TeamAccess<'_>,
) -> Result<DesignDetails, AppError> {
    let mut conn = db.pool.acquire().await?;
    authorize_team_view(&mut conn, project_id, team_id, &access).await?;

    let stored = DesignRepository
        .select_active(&mut conn, project_id)
        .await?
        .ok_or_else(AppError::no_active_design)?;
    let images = DesignImageRepository
        .select_metas(&mut conn, project_id, &stored.design.upload_ids())
        .await?;
    Ok(DesignDetails { stored, images })
}

// ---------------------------------------------------------------------------
// Garbage collection
// ---------------------------------------------------------------------------

/// Deletes uploads that no design references for more than 24 hours. Safe to
/// run on every instance: an advisory lock lets only one of them work at a
/// time. Returns the number of deleted images.
pub async fn run_garbage_collection(db: &Database) -> Result<u64, AppError> {
    let mut tx = db.pool.begin().await?;
    let got_lock: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(GC_LOCK_ID)
        .fetch_one(&mut *tx)
        .await?;
    if !got_lock {
        return Ok(0);
    }
    let images = DesignImageRepository
        .delete_orphans(&mut tx, ORPHAN_IMAGE_MAX_AGE_HOURS)
        .await?;
    tx.commit().await?;
    Ok(images)
}
