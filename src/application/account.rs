//! Data subject rights of the organiser account (the logged-in user):
//! access / portability (Art. 15, 20 GDPR) and erasure (Art. 17 GDPR).
//!
//! The participants have their own, token based way (see
//! `application::team::erase_by_token` and `GET .../team/{id}`).

use uuid::Uuid;

use crate::{
    domain::{
        audit_log::AuditLog,
        course::Course,
        plan::Plan,
        project::{Point, Project},
        team::{Note, ShareTeamConfig, Team},
    },
    error::AppError,
    infrastructure::{
        Database,
        db::{
            CourseRepository, NoteRepository, ProjectRepository, audit_log::AuditLogRepository,
            plan::PlanRepository, retention::RetentionRepository, sharing::ShareRepository,
            team::TeamRepository,
        },
    },
};

use super::project as project_app;

pub struct TeamExport {
    pub team: Team,
    pub notes: Vec<Note>,
    pub audit_log: Vec<AuditLog>,
}

pub struct ProjectExport {
    pub project: Project,
    pub start_point: Option<Point>,
    pub end_point: Option<Point>,
    pub courses: Vec<Course>,
    pub share: Option<ShareTeamConfig>,
    pub plan: Option<Plan>,
    pub teams: Vec<TeamExport>,
}

/// Everything the user has stored, in one consistent snapshot.
pub async fn export(db: &Database, user_id: &str) -> Result<Vec<ProjectExport>, AppError> {
    // REPEATABLE READ: all reads see the same state, even if the user edits
    // while the export runs.
    let mut tx = db.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;

    let ids = RetentionRepository
        .project_ids_of_user(&mut *tx, user_id)
        .await?;

    let mut result = Vec::with_capacity(ids.len());
    for id in ids {
        let project = ProjectRepository.select(&mut *tx, &id, user_id).await?;

        let start_point = match ProjectRepository
            .select_start_point_id(&mut *tx, &id, user_id)
            .await?
        {
            Some(point_id) => Some(
                crate::infrastructure::db::point::PointRepository
                    .select(&mut *tx, &point_id)
                    .await?,
            ),
            None => None,
        };
        let end_point = match ProjectRepository
            .select_end_point_id(&mut *tx, &id, user_id)
            .await?
        {
            Some(point_id) => Some(
                crate::infrastructure::db::point::PointRepository
                    .select(&mut *tx, &point_id)
                    .await?,
            ),
            None => None,
        };

        let courses = CourseRepository
            .select_all_for_project(&mut *tx, &id, user_id)
            .await?;
        let share = match ShareRepository.select(&mut *tx, &id).await {
            Ok(share) => Some(share),
            Err(AppError::ShareNotFound(_)) => None,
            Err(e) => return Err(e),
        };
        let plan = match PlanRepository.select(&mut *tx, &id, user_id).await {
            Ok(plan) => Some(plan),
            Err(AppError::PlanNotFound(..)) => None,
            Err(e) => return Err(e),
        };

        let teams_raw = TeamRepository
            .select_all_for_project(&mut *tx, &id, user_id)
            .await?;
        let mut teams = Vec::with_capacity(teams_raw.len());
        for team in teams_raw {
            let notes = NoteRepository
                .select_with_filter(&mut *tx, &id, &team.id, user_id)
                .await?;
            let audit_log = AuditLogRepository
                .select_for_team(&mut *tx, &team.id, 255, 0)
                .await?;
            teams.push(TeamExport {
                team,
                notes,
                audit_log,
            });
        }

        result.push(ProjectExport {
            project,
            start_point,
            end_point,
            courses,
            share,
            plan,
            teams,
        });
    }
    tx.commit().await?;
    Ok(result)
}

/// Deletes all projects of the user with everything that belongs to them
/// (participants, designs, images, mails, audit entries). Each project is its
/// own transaction, so a failure leaves a consistent state and the request can
/// simply be repeated. Returns the number of deleted projects.
pub async fn erase(db: &mut Database, user_id: &str) -> Result<u64, AppError> {
    let ids: Vec<Uuid> = RetentionRepository
        .project_ids_of_user(&db.pool, user_id)
        .await?;
    let mut deleted = 0u64;
    for id in ids {
        match project_app::delete_project(db, &id, user_id).await {
            Ok(()) => deleted += 1,
            // deleted by someone else in the meantime (second request, retention job)
            Err(AppError::ProjectNotFound(_)) => {}
            Err(e) => return Err(e),
        }
    }
    if deleted > 0 {
        RetentionRepository
            .log_deletion(&db.pool, "projects", "account_erasure", deleted)
            .await?;
    }
    Ok(deleted)
}
