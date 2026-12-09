//! The persons of a team: the main contact and the members with their own key.
//!
//! Every query is scoped by `team_id` (and, where a key is checked, by the project of the team),
//! so a person id alone never opens a record of another team.

use chrono::{DateTime, Utc};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{domain::person::Person, error::AppError};

pub struct PersonRepository;

#[derive(Debug, Clone, FromRow)]
struct PersonEntity {
    id: Uuid,
    team_id: Uuid,
    is_primary: bool,
    name: String,
    mail: Option<String>,
    phone: Option<String>,
    diets: Option<String>,
    diets_consent_at: Option<DateTime<Utc>>,
    diets_consent_version: Option<String>,
    access_token: Option<String>,
    created: DateTime<Utc>,
    edited: DateTime<Utc>,
}

impl PersonEntity {
    fn to_domain(self) -> Person {
        Person {
            id: self.id,
            team_id: self.team_id,
            is_primary: self.is_primary,
            name: self.name,
            mail: self.mail,
            phone: self.phone,
            diets: self.diets,
            diets_consent_at: self.diets_consent_at,
            diets_consent_version: self.diets_consent_version,
            access_token: self.access_token,
            created: self.created,
            edited: self.edited,
        }
    }
}

const COLUMNS: &str = "p.id, p.team_id, p.is_primary, p.name, p.mail, p.phone, p.diets,
    p.diets_consent_at, p.diets_consent_version, p.access_token, p.created, p.edited";

impl PersonRepository {
    /// Adds a member (never a main contact: that one is created with the team).
    #[tracing::instrument(skip(self, executor, person))]
    pub async fn insert<'e, E>(&self, executor: E, person: &Person) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query(
            "INSERT INTO person
                (id, team_id, is_primary, name, mail, phone, diets,
                 diets_consent_at, diets_consent_version, access_token, created, edited)
             VALUES ($1, $2, false, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(person.id)
        .bind(person.team_id)
        .bind(&person.name)
        .bind(&person.mail)
        .bind(&person.phone)
        .bind(&person.diets)
        .bind(person.diets_consent_at)
        .bind(&person.diets_consent_version)
        .bind(&person.access_token)
        .bind(person.created)
        .bind(person.edited)
        .execute(executor)
        .await
        .map_err(AppError::from)?;
        Ok(())
    }

    /// The main contact first, then the members in the order they were added.
    #[tracing::instrument(skip(self, executor))]
    pub async fn select_for_team<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
    ) -> Result<Vec<Person>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {COLUMNS} FROM person p WHERE p.team_id = $1 ORDER BY p.is_primary DESC, p.created, p.id"
        );
        let rows: Vec<PersonEntity> = sqlx::query_as(&query)
            .bind(team_id)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)?;
        Ok(rows.into_iter().map(PersonEntity::to_domain).collect())
    }

    /// The persons of several teams (for the plan), main contacts first.
    #[tracing::instrument(skip(self, executor, team_ids))]
    pub async fn select_for_teams<'e, E>(
        &self,
        executor: E,
        team_ids: &[Uuid],
    ) -> Result<Vec<Person>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {COLUMNS} FROM person p WHERE p.team_id = ANY($1)
             ORDER BY p.team_id, p.is_primary DESC, p.created, p.id"
        );
        let rows: Vec<PersonEntity> = sqlx::query_as(&query)
            .bind(team_ids)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)?;
        Ok(rows.into_iter().map(PersonEntity::to_domain).collect())
    }

    /// One person of a team (the team has been checked against the project by the caller).
    #[tracing::instrument(skip(self, executor))]
    pub async fn select<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
        person_id: &Uuid,
    ) -> Result<Option<Person>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!("SELECT {COLUMNS} FROM person p WHERE p.team_id = $1 AND p.id = $2");
        let row: Option<PersonEntity> = sqlx::query_as(&query)
            .bind(team_id)
            .bind(person_id)
            .fetch_optional(executor)
            .await
            .map_err(AppError::from)?;
        Ok(row.map(PersonEntity::to_domain))
    }

    /// One person together with the check that its team belongs to the project and has not
    /// canceled. This is the lookup for a person's own key: the key itself is compared by the
    /// caller in constant time.
    #[tracing::instrument(skip(self, executor))]
    pub async fn select_in_project<'e, E>(
        &self,
        executor: E,
        project_id: &Uuid,
        team_id: &Uuid,
        person_id: &Uuid,
    ) -> Result<Option<Person>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {COLUMNS} FROM person p
             INNER JOIN team t ON t.id = p.team_id
             WHERE p.id = $1 AND p.team_id = $2 AND t.project_id = $3 AND t.status <> 'canceled'
             FOR UPDATE OF p"
        );
        let row: Option<PersonEntity> = sqlx::query_as(&query)
            .bind(person_id)
            .bind(team_id)
            .bind(project_id)
            .fetch_optional(executor)
            .await
            .map_err(AppError::from)?;
        Ok(row.map(PersonEntity::to_domain))
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn count_for_team<'e, E>(&self, executor: E, team_id: &Uuid) -> Result<i64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar("SELECT COUNT(*) FROM person WHERE team_id = $1")
            .bind(team_id)
            .fetch_one(executor)
            .await
            .map_err(AppError::from)
    }

    /// Overwrites what a person (or the organiser) may change. The key and the role stay.
    #[tracing::instrument(skip(self, executor, person))]
    pub async fn update<'e, E>(&self, executor: E, person: &Person) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let affected = sqlx::query(
            "UPDATE person
             SET name = $1, mail = $2, phone = $3, diets = $4,
                 diets_consent_at = $5, diets_consent_version = $6, edited = $7
             WHERE id = $8 AND team_id = $9",
        )
        .bind(&person.name)
        .bind(&person.mail)
        .bind(&person.phone)
        .bind(&person.diets)
        .bind(person.diets_consent_at)
        .bind(&person.diets_consent_version)
        .bind(person.edited)
        .bind(person.id)
        .bind(person.team_id)
        .execute(executor)
        .await
        .map_err(AppError::from)?
        .rows_affected();
        if affected == 0 {
            return Err(AppError::person_not_found());
        }
        Ok(())
    }

    /// Makes `new_primary` the main contact of the team and the former main contact a member with
    /// the key `demoted_token`. The team data (mail, phone, dietary information, contact name) is
    /// the data of the main contact, so it changes with them. Runs in the caller's transaction.
    #[tracing::instrument(skip(self, conn, demoted_token))]
    pub async fn swap_primary(
        &self,
        conn: &mut sqlx::PgConnection,
        team_id: &Uuid,
        new_primary: &Uuid,
        demoted_token: &str,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        // The unique index allows one main contact per team: demote the old one first.
        sqlx::query(
            "UPDATE person SET is_primary = false, access_token = $1, edited = $2
             WHERE team_id = $3 AND is_primary",
        )
        .bind(demoted_token)
        .bind(now)
        .bind(team_id)
        .execute(&mut *conn)
        .await
        .map_err(AppError::from)?;
        let affected = sqlx::query(
            "UPDATE person SET is_primary = true, access_token = NULL, edited = $1
             WHERE id = $2 AND team_id = $3",
        )
        .bind(now)
        .bind(new_primary)
        .bind(team_id)
        .execute(&mut *conn)
        .await
        .map_err(AppError::from)?
        .rows_affected();
        if affected == 0 {
            return Err(AppError::person_not_found());
        }
        Ok(())
    }

    /// Deletes a member and everything about them. The main contact is never deleted here: it
    /// goes with the team.
    #[tracing::instrument(skip(self, executor))]
    pub async fn delete_member<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
        person_id: &Uuid,
    ) -> Result<bool, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query("DELETE FROM person WHERE id = $1 AND team_id = $2 AND NOT is_primary")
            .bind(person_id)
            .bind(team_id)
            .execute(executor)
            .await
            .map_err(AppError::from)
            .map(|r| r.rows_affected() > 0)
    }
}
