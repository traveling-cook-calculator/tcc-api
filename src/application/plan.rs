use std::collections::HashSet;

use uuid::Uuid;

use crate::{
    api::auth::ACCESS_TOKEN_HEADER,
    domain::{
        Course,
        team::{Team, TeamStatus},
    },
    error::AppError,
    infrastructure::{
        Database,
        db::{
            CourseRepository, design::DesignRepository, plan::PlanRepository,
            sharing::ShareRepository, team::TeamRepository,
        },
    },
};

pub use crate::domain::plan::{Hosting, Plan};

pub async fn create_or_update(
    db: &mut Database,
    data: Plan,
    user_id: &str,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    let mut to_save_plan = data.clone();
    to_save_plan.stale_at = None;

    PlanRepository
        .upsert(&mut *tx, &to_save_plan, user_id)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn delete(db: &mut Database, project_id: &Uuid, user_id: &str) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    PlanRepository.delete(&mut *tx, project_id, user_id).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn confirm_plan(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    PlanRepository
        .mark_not_stale(&mut *tx, project_id, user_id)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn get_by_id(db: &Database, project_id: &Uuid, user_id: &str) -> Result<Plan, AppError> {
    let mut tx = db.pool.begin().await?;
    PlanRepository.select(&mut *tx, project_id, user_id).await
}

#[tracing::instrument(skip(db, access_token))]
pub async fn get_team_plan_by_id(
    db: &Database,
    project_id: &Uuid,
    team_id: &Uuid,
    user_id: Option<&str>,
    access_token: Option<&str>,
) -> Result<(Vec<Team>, Vec<Course>, Vec<Uuid>, Vec<(Uuid, Uuid)>), AppError> {
    let mut tx = db.pool.begin().await?;

    let _ = if let Some(user_id) = user_id {
        TeamRepository
            .select(&mut *tx, team_id, project_id, user_id)
            .await?
    } else if let Some(access_token) = access_token {
        let team = TeamRepository
            .select_by_token(&mut *tx, project_id, team_id, access_token)
            .await?;
        // A canceled team gets no data any more, only this information.
        if team.status == TeamStatus::Canceled {
            return Err(AppError::team_canceled_no_data());
        }
        // A registration that has not been admitted yet must not read other teams' addresses and
        // phone numbers: a team in review, or one whose mail address is not confirmed although
        // the organiser requires that. (Art. 5 Abs. 1 lit. c, Art. 25, Art. 32 GDPR)
        let share = ShareRepository.select(&mut *tx, project_id).await?;
        if team.status == TeamStatus::Review
            || (share.require_email_verification && team.email_verified_at.is_none())
        {
            return Err(AppError::team_not_released());
        }
        // Teams see their plan only once the organiser has chosen the design it is shown in.
        // (The organiser's own preview, the JWT branch above, is not held back.)
        if !DesignRepository.has_active(&mut *tx, project_id).await? {
            return Err(AppError::no_active_design());
        }
        team
    } else {
        return Err(AppError::missing_header(ACCESS_TOKEN_HEADER.to_string()));
    };

    let plan = if let Some(plan) = PlanRepository.select_unsafe(&mut *tx, project_id).await? {
        plan
    } else {
        return Err(AppError::plan_not_found(
            user_id.map_or_else(|| "NONE", |u| u),
            *project_id,
        ));
    };

    if plan.stale_at.is_some() {
        return Err(AppError::plan_is_stale(*project_id));
    }

    let mut all_team_id_list = HashSet::new();

    let mut guest_list = Vec::new();
    let mut visitations = Vec::new();
    for host in &plan.hosting_list {
        if host.host == *team_id {
            guest_list = host.guest_list.clone();
            visitations.push((host.name, host.host));
            all_team_id_list.insert(host.host);
            all_team_id_list.extend(host.guest_list.clone());
        }

        if host.guest_list.contains(team_id) {
            visitations.push((host.name, host.host));
            all_team_id_list.insert(host.host);
        }
    }

    let team_list = TeamRepository
        .select_list_unsafe(&mut *tx, project_id, all_team_id_list.into_iter().collect())
        .await?;

    let course_list = CourseRepository
        .select_all_for_project_unsafe(&mut *tx, project_id)
        .await?;

    Ok((team_list, course_list, guest_list, visitations))
}
