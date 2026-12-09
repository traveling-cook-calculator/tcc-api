use uuid::Uuid;

use crate::{
    domain::Course,
    error::AppError,
    infrastructure::{
        Database,
        db::{CourseRepository, ProjectRepository},
    },
};

/// A Cook & Run has exactly three courses (starter, main course, dessert). The plan calculation
/// is built for three, so a project can never have more.
pub const MAX_COURSES_PER_PROJECT: i64 = 3;

pub(crate) async fn get_list(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
) -> Result<Vec<Course>, AppError> {
    let mut tx = db.pool.begin().await?;

    // Fail with 404 if the project does not exist or belongs to another user,
    // instead of silently returning an empty list.
    ProjectRepository
        .select(&mut *tx, project_id, user_id)
        .await?;

    CourseRepository
        .select_all_for_project(&mut *tx, project_id, user_id)
        .await
}

pub(crate) async fn delete(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    course_id: &Uuid,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    CourseRepository
        .delete_for_project(&mut *tx, course_id, project_id, user_id)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn update(
    db: &mut Database,
    user_id: &str,
    data: &Course,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    CourseRepository.update(&mut *tx, data, user_id).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn create(db: &mut Database, user_id: &str, data: &Course) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;

    // Locks the project row (and checks ownership) before counting, so that
    // concurrent course creations for the same project are serialized and the
    // limit cannot be exceeded by a race.
    ProjectRepository
        .lock_for_owner(&mut *tx, &data.project_id, user_id)
        .await?;
    let count = CourseRepository.count(&mut *tx, &data.project_id).await?;
    if count >= MAX_COURSES_PER_PROJECT {
        return Err(AppError::course_limit_reached(data.project_id));
    }

    CourseRepository.insert(&mut *tx, data).await?;
    tx.commit().await?;

    Ok(())
}
