use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    domain::plan::PlanSortOption,
    error::AppError,
    infrastructure::{
        Database,
        db::{
            EmailOutboxRepository, ProjectRepository, address::AddressRepository,
            audit_log::AuditLogRepository, plan::PlanRepository, point::PointRepository,
            team::TeamRepository,
        },
    },
};

pub use crate::domain::project::{Point, Project};

#[derive(Debug, Clone)]
pub struct ProjectMeta {
    pub id: Uuid,
    pub user_id: String,
    pub name: String,
    pub created: DateTime<Utc>,
    pub edited: DateTime<Utc>,
    pub occur: DateTime<Utc>,
    pub admin_notification_email: Option<String>,
}

impl ProjectMeta {
    fn from_project(project: Project) -> Self {
        ProjectMeta {
            id: project.id,
            user_id: project.user_id,
            name: project.name,
            created: project.created,
            edited: project.edited,
            occur: project.occur,
            admin_notification_email: project.admin_notification_email,
        }
    }
}

/// Maximum number of projects a single user may own. Keeping this at `u8::MAX`
/// guarantees that the `u8` counters used for pagination can never overflow.
pub const MAX_PROJECTS_PER_USER: u8 = u8::MAX;

/// Creates a project.
///
/// Fails with `ProjectLimitReached` (400) if the user already owns
/// `MAX_PROJECTS_PER_USER` projects and with `ProjectAlreadyExists` (409) if a
/// project with the same id already exists.
pub async fn create_project(db: &mut Database, data: ProjectMeta) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    // Serialize concurrent creations of the same user. Without this lock two
    // transactions could both count 254 projects and both insert one more.
    // The lock is held until the transaction ends, so the count below always
    // includes every previously committed project.
    ProjectRepository
        .lock_user_quota(&mut *tx, &data.user_id)
        .await?;

    // `count_by_user` saturates at `u8::MAX`, so this check also holds for
    // legacy data that already exceeds the limit.
    let project_count = ProjectRepository
        .count_by_user(&mut *tx, &data.user_id)
        .await?;
    if project_count >= MAX_PROJECTS_PER_USER {
        return Err(AppError::project_limit_reached(MAX_PROJECTS_PER_USER));
    }

    ProjectRepository.insert(&mut *tx, &data).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn update_project_meta(
    db: &mut Database,
    user_id: &str,
    data: &ProjectMeta,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    ProjectRepository
        .update_meta(&mut *tx, &data.id, user_id, data)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Deletes a project with everything that belongs to it.
///
/// The database cascades teams (and their notes), courses, share config, plan,
/// designs and uploaded images. Not removed by a cascade, and therefore deleted
/// explicitly in the same transaction: the start/end points and the addresses of
/// points and teams (the project and the teams reference them, not the other
/// way round), and the participant data that has no foreign key to the team
/// (audit entries, queued and sent e-mails).
pub async fn delete_project(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    // Serializes against concurrent changes and answers "not found" for
    // projects of other users.
    ProjectRepository
        .lock_for_owner(&mut *tx, project_id, user_id)
        .await?;

    let mut address_ids = TeamRepository
        .select_address_ids_for_project(&mut *tx, project_id)
        .await?;
    let mut point_ids = Vec::new();
    let start = ProjectRepository
        .select_start_point_id(&mut *tx, project_id, user_id)
        .await?;
    let end = ProjectRepository
        .select_end_point_id(&mut *tx, project_id, user_id)
        .await?;
    for point_id in [start, end].into_iter().flatten() {
        let point = PointRepository.select(&mut *tx, &point_id).await?;
        address_ids.push(point.address.id);
        point_ids.push(point_id);
    }
    address_ids.sort();
    address_ids.dedup();
    point_ids.sort();
    point_ids.dedup();

    AuditLogRepository
        .delete_for_project(&mut *tx, project_id)
        .await?;
    EmailOutboxRepository
        .delete_for_project(&mut *tx, project_id)
        .await?;

    ProjectRepository
        .delete(&mut *tx, project_id, user_id)
        .await?;

    for point_id in &point_ids {
        PointRepository.delete(&mut *tx, point_id).await?;
    }
    for address_id in &address_ids {
        AddressRepository.delete(&mut *tx, address_id).await?;
    }

    tx.commit().await?;
    Ok(())
}

pub async fn get_list_of_project_meta(
    db: &Database,
    user_id: &str,
    limit: u8,
    offset: u8,
    sort: PlanSortOption,
) -> Result<(u8, Vec<ProjectMeta>), AppError> {
    let mut tx = db.pool.begin().await?;
    let total = ProjectRepository.count_by_user(&mut *tx, &user_id).await?;
    let projects = ProjectRepository
        .select_page(&mut *tx, user_id, limit, offset, sort)
        .await?;
    Ok((
        total,
        projects
            .into_iter()
            .map(ProjectMeta::from_project)
            .collect(),
    ))
}

pub async fn get_project_meta(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<ProjectMeta, AppError> {
    let mut tx = db.pool.begin().await?;
    let project = ProjectRepository
        .select(&mut *tx, project_id, user_id)
        .await?;
    Ok(ProjectMeta::from_project(project))
}

pub async fn get_project_start_point(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<Option<Point>, AppError> {
    let mut tx = db.pool.begin().await?;
    match ProjectRepository
        .select_start_point_id(&mut *tx, project_id, user_id)
        .await?
    {
        Some(id) => Ok(Some(PointRepository.select(&mut *tx, &id).await?)),
        None => Ok(None),
    }
}

pub async fn get_project_end_point(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<Option<Point>, AppError> {
    let mut tx = db.pool.begin().await?;
    match ProjectRepository
        .select_end_point_id(&mut *tx, project_id, user_id)
        .await?
    {
        Some(id) => Ok(Some(PointRepository.select(&mut *tx, &id).await?)),
        None => Ok(None),
    }
}

pub async fn set_project_start_point(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    data: &Point,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    let previous_id = ProjectRepository
        .select_start_point_id(&mut *tx, project_id, user_id)
        .await?;

    AddressRepository.insert(&mut *tx, &data.address).await?;
    PointRepository.insert(&mut *tx, data).await?;
    ProjectRepository
        .update_start_point(&mut *tx, project_id, user_id, &data.id)
        .await?;

    if let Some(previous_id) = previous_id {
        let previous = PointRepository.select(&mut *tx, &previous_id).await?;
        PointRepository.delete(&mut *tx, &previous_id).await?;
        AddressRepository
            .delete(&mut *tx, &previous.address.id)
            .await?;
    }

    PlanRepository
        .mark_stale_if_not_set_unsafe(&mut *tx, project_id, &Utc::now())
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn set_project_end_point(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    data: &Point,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    let previous_id = ProjectRepository
        .select_end_point_id(&mut *tx, project_id, user_id)
        .await?;

    AddressRepository.insert(&mut *tx, &data.address).await?;
    PointRepository.insert(&mut *tx, data).await?;
    ProjectRepository
        .update_end_point(&mut *tx, project_id, user_id, &data.id)
        .await?;

    if let Some(previous_id) = previous_id {
        let previous = PointRepository.select(&mut *tx, &previous_id).await?;
        PointRepository.delete(&mut *tx, &previous_id).await?;
        AddressRepository
            .delete(&mut *tx, &previous.address.id)
            .await?;
    }

    PlanRepository
        .mark_stale_if_not_set_unsafe(&mut *tx, project_id, &Utc::now())
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn delete_project_start_point(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    let point_id = ProjectRepository
        .select_start_point_id(&mut *tx, project_id, user_id)
        .await?
        .ok_or(AppError::start_point_not_found(*project_id))?;
    let point = PointRepository.select(&mut *tx, &point_id).await?;

    ProjectRepository
        .clear_start_point(&mut *tx, project_id, user_id)
        .await?;
    PointRepository.delete(&mut *tx, &point_id).await?;
    AddressRepository
        .delete(&mut *tx, &point.address.id)
        .await?;

    PlanRepository
        .mark_stale_if_not_set_unsafe(&mut *tx, project_id, &Utc::now())
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn delete_project_end_point(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    let point_id = ProjectRepository
        .select_end_point_id(&mut *tx, project_id, user_id)
        .await?
        .ok_or(AppError::end_point_not_found(*project_id))?;
    let point = PointRepository.select(&mut *tx, &point_id).await?;

    ProjectRepository
        .clear_end_point(&mut *tx, project_id, user_id)
        .await?;
    PointRepository.delete(&mut *tx, &point_id).await?;
    AddressRepository
        .delete(&mut *tx, &point.address.id)
        .await?;

    PlanRepository
        .mark_stale_if_not_set_unsafe(&mut *tx, project_id, &Utc::now())
        .await?;
    tx.commit().await?;
    Ok(())
}
