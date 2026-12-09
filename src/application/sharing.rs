use uuid::Uuid;

use crate::{
    error::AppError::{self},
    infrastructure::{
        Database,
        db::{
            ProjectRepository, design::DesignRepository, sharing::ShareRepository,
            team::TeamRepository,
        },
    },
};

pub use crate::domain::team::ShareTeamConfig;

pub async fn get_by_id(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<ShareTeamConfig, AppError> {
    let mut tx = db.pool.begin().await?;
    let _ = ProjectRepository
        .select(&mut *tx, project_id, user_id)
        .await?;
    ShareRepository.select(&mut *tx, &project_id).await
}

/// What the public pages (share link and team link) may know about a project.
pub struct PublicShare {
    pub project_name: String,
    /// The day of the event (the project's `occur`).
    pub event_date: chrono::DateTime<chrono::Utc>,
    pub config: ShareTeamConfig,
    /// `max_teams` is reached (canceled teams do not count). Only the fact is public, not the
    /// number of registrations.
    pub registration_full: bool,
    /// The organiser has chosen a design: only then do teams get to see their plan.
    pub plan_published: bool,
}

/// What the public registration page (share link) may see: the name of the
/// project, its share configuration and two facts the page needs to explain itself. No
/// authentication and no owner check: the project id in the link is the (unguessable) UUID the
/// organiser hands out, and the same id already allows `POST .../team/{id}`.
pub async fn get_public(db: &Database, project_id: &Uuid) -> Result<PublicShare, AppError> {
    let mut conn = db.pool.acquire().await?;
    let project = ProjectRepository
        .select_unsafe(&mut *conn, project_id)
        .await?;
    let config = ShareRepository.select(&mut *conn, project_id).await?;
    let registration_full = match config.max_teams {
        Some(max_teams) => {
            TeamRepository
                .count_not_canceled_for_project(&mut *conn, project_id)
                .await?
                >= max_teams
        }
        None => false,
    };
    let plan_published = DesignRepository.has_active(&mut *conn, project_id).await?;
    Ok(PublicShare {
        project_name: project.name,
        event_date: project.occur,
        config,
        registration_full,
        plan_published,
    })
}

pub async fn create(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    data: &ShareTeamConfig,
) -> Result<(), AppError> {
    data.check_consistency().map_err(AppError::bad_request)?;
    let mut tx = db.pool.begin().await?;
    let _ = ProjectRepository
        .select(&mut *tx, project_id, user_id)
        .await?;
    ShareRepository.upsert(&mut *tx, project_id, data).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn update(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    data: &ShareTeamConfig,
) -> Result<(), AppError> {
    data.check_consistency().map_err(AppError::bad_request)?;
    let mut tx = db.pool.begin().await?;

    let _ = ProjectRepository
        .select(&mut *tx, project_id, user_id)
        .await?;

    ShareRepository.upsert(&mut *tx, project_id, data).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn delete(db: &mut Database, project_id: &Uuid, user_id: &str) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    let _ = ProjectRepository
        .select(&mut *tx, project_id, user_id)
        .await?;
    ShareRepository.delete(&mut *tx, project_id).await?;
    tx.commit().await?;
    Ok(())
}
