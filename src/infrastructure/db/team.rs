use chrono::{DateTime, Utc};
use sqlx::prelude::FromRow;
use uuid::Uuid;

use crate::domain::address::Address;
use crate::domain::team::{Team, TeamSortOption, TeamStatus};
use crate::error::AppError;
use crate::infrastructure::db::address::AddressEntity;

/// Compares two tokens without leaking where they differ.
pub(crate) fn token_matches(stored: &str, provided: &str) -> bool {
    use subtle::ConstantTimeEq;
    stored.as_bytes().ct_eq(provided.as_bytes()).into()
}

pub struct TeamRepository;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "team_status", rename_all = "snake_case")]
enum TeamStatusEntity {
    Active,
    Review,
    Canceled,
}

impl TeamStatusEntity {
    fn from_domain(status: TeamStatus) -> Self {
        match status {
            TeamStatus::Active => TeamStatusEntity::Active,
            TeamStatus::Review => TeamStatusEntity::Review,
            TeamStatus::Canceled => TeamStatusEntity::Canceled,
        }
    }

    fn to_domain(&self) -> TeamStatus {
        match self {
            TeamStatusEntity::Active => TeamStatus::Active,
            TeamStatusEntity::Review => TeamStatus::Review,
            TeamStatusEntity::Canceled => TeamStatus::Canceled,
        }
    }
}

#[derive(Debug)]
enum TeamSortOptionEntity {
    NameAsc,
    NameDesc,
    CreatedAsc,
    CreatedDesc,
}

impl TeamSortOptionEntity {
    fn from_domain(team_sort_option: TeamSortOption) -> Self {
        match team_sort_option {
            TeamSortOption::CreatedAsc => TeamSortOptionEntity::CreatedAsc,
            TeamSortOption::CreatedDesc => TeamSortOptionEntity::CreatedDesc,
            TeamSortOption::NameAsc => TeamSortOptionEntity::NameAsc,
            TeamSortOption::NameDesc => TeamSortOptionEntity::NameDesc,
        }
    }

    fn order_by_clause(&self) -> &'static str {
        match self {
            TeamSortOptionEntity::NameAsc => "t.name ASC",
            TeamSortOptionEntity::NameDesc => "t.name DESC",
            TeamSortOptionEntity::CreatedAsc => "t.created ASC",
            TeamSortOptionEntity::CreatedDesc => "t.created DESC",
        }
    }
}

#[derive(Debug, Clone, FromRow)]
struct TeamEntity {
    #[sqlx(rename = "team_id")]
    id: Uuid,
    project_id: Uuid,
    created_by_user: Option<String>,
    name: String,
    created: DateTime<Utc>,
    edited: DateTime<Utc>,
    address: Uuid,
    mail: Option<String>,
    phone: Option<String>,
    members: Option<i32>,
    diets: Option<String>,
    status: TeamStatusEntity,
    canceled_at: Option<DateTime<Utc>>,
    cancel_reason: Option<String>,
    access_token: String,
    email_verified_at: Option<DateTime<Utc>>,
    verification_resend_count: i32,
    last_route_hash: Option<String>,
    diets_consent_at: Option<DateTime<Utc>>,
    diets_consent_version: Option<String>,
    adult_confirmed_at: Option<DateTime<Utc>>,
    contact_name: Option<String>,
}

impl TeamEntity {
    fn from_domain(team: &Team) -> Self {
        TeamEntity {
            id: team.id,
            project_id: team.project_id,
            created_by_user: team.created_by_user.clone(),
            name: team.name.clone(),
            created: team.created,
            edited: team.edited,
            address: team.address.id,
            mail: team.mail.clone(),
            phone: team.phone.clone(),
            members: team.members.map(|m| m as i32),
            diets: team.diets.clone(),
            status: TeamStatusEntity::from_domain(team.status),
            canceled_at: team.canceled_at,
            cancel_reason: team.cancel_reason.clone(),
            access_token: team.access_token.clone(),
            email_verified_at: team.email_verified_at,
            verification_resend_count: team.verification_resend_count as i32,
            last_route_hash: team.last_route_hash.clone(),
            diets_consent_at: team.diets_consent_at,
            diets_consent_version: team.diets_consent_version.clone(),
            adult_confirmed_at: team.adult_confirmed_at,
            contact_name: team.contact_name.clone(),
        }
    }

    fn to_domain(&self) -> Team {
        Team {
            id: self.id,
            project_id: self.project_id,
            created_by_user: self.created_by_user.clone(),
            name: self.name.clone(),
            created: self.created,
            edited: self.edited,
            address: Address::default(),
            mail: self.mail.clone(),
            phone: self.phone.clone(),
            members: self.members.map(|m| m as u32),
            diets: self.diets.clone(),
            status: self.status.to_domain(),
            canceled_at: self.canceled_at,
            cancel_reason: self.cancel_reason.clone(),
            access_token: self.access_token.clone(),
            email_verified_at: self.email_verified_at,
            verification_resend_count: self.verification_resend_count as u32,
            last_route_hash: self.last_route_hash.clone(),
            diets_consent_at: self.diets_consent_at,
            diets_consent_version: self.diets_consent_version.clone(),
            adult_confirmed_at: self.adult_confirmed_at,
            contact_name: self.contact_name.clone(),
        }
    }
}

#[derive(FromRow)]
struct TeamWithAddressRow {
    #[sqlx(flatten)]
    team: TeamEntity,
    #[sqlx(flatten)]
    address: AddressEntity,
}

impl TeamWithAddressRow {
    fn to_domain(&self) -> Team {
        Team {
            id: self.team.id,
            project_id: self.team.project_id,
            created_by_user: self.team.created_by_user.clone(),
            name: self.team.name.clone(),
            created: self.team.created,
            edited: self.team.edited,
            address: self.address.to_domain(),
            mail: self.team.mail.clone(),
            phone: self.team.phone.clone(),
            members: self.team.members.map(|m| m as u32),
            diets: self.team.diets.clone(),
            status: self.team.status.to_domain(),
            canceled_at: self.team.canceled_at,
            cancel_reason: self.team.cancel_reason.clone(),
            access_token: self.team.access_token.clone(),
            email_verified_at: self.team.email_verified_at,
            verification_resend_count: self.team.verification_resend_count as u32,
            last_route_hash: self.team.last_route_hash.clone(),
            diets_consent_at: self.team.diets_consent_at,
            diets_consent_version: self.team.diets_consent_version.clone(),
            adult_confirmed_at: self.team.adult_confirmed_at,
            contact_name: self.team.contact_name.clone(),
        }
    }
}

/// Join that adds the main contact person (mail, phone, diets) to a team row.
const PRIMARY_PERSON_JOIN: &str = "LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary";

const TEAM_COLUMS: &str = "
    t.id AS team_id, t.project_id, t.created_by_user, t.name, t.created, t.edited,
    t.address, pp.mail, pp.phone, t.members, pp.diets,
    t.status, t.canceled_at, t.cancel_reason, t.access_token,
    t.email_verified_at, t.verification_resend_count, t.last_route_hash,
    pp.diets_consent_at, pp.diets_consent_version, t.adult_confirmed_at,
    pp.name AS contact_name
";

const TEAM_ADDRESS_COLUMNS: &str = "
    t.id AS team_id, t.project_id, t.created_by_user, t.name, t.created, t.edited,
    t.address, pp.mail, pp.phone, t.members, pp.diets,
    t.status, t.canceled_at, t.cancel_reason, t.access_token,
    t.email_verified_at, t.verification_resend_count, t.last_route_hash,
    pp.diets_consent_at, pp.diets_consent_version, t.adult_confirmed_at,
    pp.name AS contact_name,
    a.id, a.address_text, a.latitude, a.longitude";

impl TeamRepository {
    /// Idempotent on a unique-constraint clash (23505), matching the other
    /// `insert` methods in this module.
    #[tracing::instrument(skip(self, executor, data))]
    pub async fn insert<'e, E>(&self, executor: E, data: &Team) -> Result<(), AppError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Postgres>,
    {
        let team = TeamEntity::from_domain(data);

        // One statement: the team and its main contact person (who holds the mail, phone and
        // diets) are created together.
        let result = sqlx::query(
            "WITH t AS (
                 INSERT INTO team
                    (id, project_id, created_by_user, name, created, edited,
                     address, members,
                     status, canceled_at, cancel_reason, access_token,
                     email_verified_at, verification_resend_count, last_route_hash,
                     adult_confirmed_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
                 RETURNING id
             )
             INSERT INTO person
                (id, team_id, is_primary, name, mail, phone, diets,
                 diets_consent_at, diets_consent_version, created, edited)
             SELECT gen_random_uuid(), t.id, true, COALESCE($17, $4), $18, $19, $20, $21, $22, $5, $6
             FROM t",
        )
        .bind(team.id)
        .bind(team.project_id)
        .bind(&team.created_by_user)
        .bind(&team.name)
        .bind(team.created)
        .bind(team.edited)
        .bind(team.address)
        .bind(team.members)
        .bind(team.status)
        .bind(team.canceled_at)
        .bind(&team.cancel_reason)
        .bind(&team.access_token)
        .bind(team.email_verified_at)
        .bind(team.verification_resend_count)
        .bind(&team.last_route_hash)
        .bind(team.adult_confirmed_at)
        .bind(&team.contact_name)
        .bind(&team.mail)
        .bind(&team.phone)
        .bind(&team.diets)
        .bind(team.diets_consent_at)
        .bind(&team.diets_consent_version)
        .execute(executor)
        .await;

        match result {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(db_err)) if db_err.code().as_deref() == Some("23505") => {
                Ok(())
            }
            Err(e) => Err(AppError::from(e)),
        }
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn count_for_project<'e, E>(
        &self,
        executor: E,
        project_id_filter: &Uuid,
    ) -> Result<u8, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar::<_, i64>(
            r#"
        SELECT COUNT(*) FROM team t
        INNER JOIN project car ON car.id = t.project_id
        WHERE car.id = $1
        "#,
        )
        .bind(project_id_filter)
        .fetch_one(executor)
        .await
        .map_err(AppError::from)
        // Saturates (the table could hold more rows than the limit allows).
        .map(|count| count.clamp(0, i64::from(u8::MAX)) as u8)
    }

    /// Teams that still take part, i.e. everything but the canceled ones. This is the number
    /// the share configuration's `max_teams` is compared with: a team that canceled frees its
    /// place.
    #[tracing::instrument(skip(self, executor))]
    pub async fn count_not_canceled_for_project<'e, E>(
        &self,
        executor: E,
        project_id_filter: &Uuid,
    ) -> Result<u8, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM team WHERE project_id = $1 AND status <> 'canceled'",
        )
        .bind(project_id_filter)
        .fetch_one(executor)
        .await
        .map_err(AppError::from)
        .map(|count| count.clamp(0, i64::from(u8::MAX)) as u8)
    }

    /// Backs `team::get_list` (admin team list in `get.rs`).
    #[tracing::instrument(skip(self, executor))]
    pub async fn select_page_meta_for_project<'e, E>(
        &self,
        executor: E,
        project_id_filter: &Uuid,
        user_id_filter: &str,
        limit: u8,
        offset: u8,
        team_sort_option: Option<TeamSortOption>,
    ) -> Result<Vec<Team>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let sort = team_sort_option.map_or(
            TeamSortOptionEntity::CreatedAsc,
            TeamSortOptionEntity::from_domain,
        );

        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN project car ON car.id = t.project_id
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE car.id = $1 AND car.user_id = $2
             ORDER BY {}
             LIMIT $3 OFFSET $4",
            TEAM_ADDRESS_COLUMNS,
            sort.order_by_clause()
        );

        let rows: Vec<TeamWithAddressRow> = sqlx::query_as(&query)
            .bind(project_id_filter)
            .bind(user_id_filter)
            .bind(limit as i64)
            .bind(offset as i64)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)?;

        Ok(rows.iter().map(TeamWithAddressRow::to_domain).collect())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn select_all_for_project<'e, E>(
        &self,
        executor: E,
        project_id_filter: &Uuid,
        user_id_filter: &str,
    ) -> Result<Vec<Team>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN project car ON car.id = t.project_id
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE car.id = $1 AND car.user_id = $2
             ORDER BY t.created ASC",
            TEAM_ADDRESS_COLUMNS
        );

        let rows: Vec<TeamWithAddressRow> = sqlx::query_as(&query)
            .bind(project_id_filter)
            .bind(user_id_filter)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)?;

        Ok(rows.iter().map(TeamWithAddressRow::to_domain).collect())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn select_list_unsafe<'e, E>(
        &self,
        executor: E,
        project_id_filter: &Uuid,
        team_id_list: Vec<Uuid>,
    ) -> Result<Vec<Team>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE t.project_id = $1 AND t.id = ANY($2)
             ORDER BY t.created ASC",
            TEAM_ADDRESS_COLUMNS
        );

        let rows: Vec<TeamWithAddressRow> = sqlx::query_as(&query)
            .bind(project_id_filter)
            .bind(team_id_list)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)?;

        Ok(rows.iter().map(TeamWithAddressRow::to_domain).collect())
    }

    /// Backs `team::get` (admin single-team lookup in `get.rs`).
    #[tracing::instrument(skip(self, executor))]
    pub async fn select<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        project_id_filter: &Uuid,
        user_id_filter: &str,
    ) -> Result<Team, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN project car ON car.id = t.project_id
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE t.id = $1 AND car.id = $2 AND car.user_id = $3",
            TEAM_ADDRESS_COLUMNS
        );

        let row: TeamWithAddressRow = sqlx::query_as(&query)
            .bind(id_filter)
            .bind(project_id_filter)
            .bind(user_id_filter)
            .fetch_one(executor)
            .await
            .map_err(|e| match e {
                sqlx::Error::RowNotFound => AppError::team_not_found(
                    *id_filter,
                    user_id_filter.to_string(),
                    *project_id_filter,
                ),
                other => AppError::from(other),
            })?;

        Ok(row.to_domain())
    }

    /// Self-service access for participants: lookup purely via the
    /// deeplink token, without knowing project_id/user_id. Backs
    /// `team::get_by_token_with_deadline` in `get.rs`, alongside
    /// `select_edit_deadline_by_token` below.
    #[tracing::instrument(skip(self, executor, access_token))]
    pub async fn select_by_token<'e, E>(
        &self,
        executor: E,
        project_id: &Uuid,
        team_id: &Uuid,
        access_token: &str,
    ) -> Result<Team, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        // The token is compared in Rust in constant time, not by the database
        // (`=` on text is not constant time). A wrong token and a missing team
        // produce the same error and do comparable work.
        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE t.id = $1 AND t.project_id = $2",
            TEAM_ADDRESS_COLUMNS
        );

        let row: Option<TeamWithAddressRow> = sqlx::query_as(&query)
            .bind(team_id)
            .bind(project_id)
            .fetch_optional(executor)
            .await
            .map_err(AppError::from)?;

        match row {
            Some(row) => {
                let team = row.to_domain();
                if token_matches(&team.access_token, access_token) {
                    Ok(team)
                } else {
                    Err(AppError::team_not_found_by_token())
                }
            }
            None => {
                let _ = token_matches(&"0".repeat(access_token.len().min(256)), access_token);
                Err(AppError::team_not_found_by_token())
            }
        }
    }

    /// Teams of one project by id, WITH their address text (in contrast to
    /// `select_by_ids_for_project`, whose result carries an empty address).
    /// Not scoped by owner: for the mail worker, which works on queued rows.
    #[tracing::instrument(skip(self, executor, team_ids))]
    pub async fn select_with_address_by_ids_unsafe<'e, E>(
        &self,
        executor: E,
        project_id_filter: &Uuid,
        team_ids: &[Uuid],
    ) -> Result<Vec<Team>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE t.project_id = $1 AND t.id = ANY($2)",
            TEAM_ADDRESS_COLUMNS
        );
        let rows: Vec<TeamWithAddressRow> = sqlx::query_as(&query)
            .bind(project_id_filter)
            .bind(team_ids)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)?;
        Ok(rows.iter().map(TeamWithAddressRow::to_domain).collect())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn select_by_id_unsafe<'e, E>(&self, executor: E, id: &Uuid) -> Result<Team, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE t.id = $1",
            TEAM_ADDRESS_COLUMNS
        );

        let row: TeamWithAddressRow = sqlx::query_as(&query)
            .bind(id)
            .fetch_one(executor)
            .await
            .map_err(|e| match e {
                sqlx::Error::RowNotFound => {
                    AppError::TeamNotFound(*id, "NONE".to_string(), Uuid::nil())
                }
                other => AppError::from(other),
            })?;

        Ok(row.to_domain())
    }

    /// Row-locking variant of `select`, for callers that need to read the
    /// current state and then update it in the same transaction (e.g. an
    /// audit-diffed update). Matches admin ownership OR
    /// `created_by_user`, as the original admin-update lookup did.
    #[tracing::instrument(skip(self, executor))]
    pub async fn select_locked_for_admin_update<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        project_id_filter: &Uuid,
        user_id_filter: &str,
    ) -> Result<Option<Team>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE t.id = $1
               AND (
                   t.project_id IN (
                       SELECT id FROM project WHERE id = $2 AND user_id = $3
                   )
                   OR t.created_by_user = $3
               )
             FOR UPDATE OF t",
            TEAM_ADDRESS_COLUMNS
        );

        let row: Option<TeamWithAddressRow> = sqlx::query_as(&query)
            .bind(id_filter)
            .bind(project_id_filter)
            .bind(user_id_filter)
            .fetch_optional(executor)
            .await
            .map_err(AppError::from)?;

        Ok(row.map(|r| r.to_domain()))
    }

    /// Row-locking lookup by token, for the self-service update path.
    #[tracing::instrument(skip(self, executor, access_token))]
    pub async fn select_locked_by_token<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        project_id_filter: &Uuid,
        access_token: &str,
    ) -> Result<Option<Team>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = format!(
            "SELECT {}
             FROM team t
             INNER JOIN address a ON a.id = t.address
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE t.id = $1 AND t.project_id = $2
             FOR UPDATE OF t",
            TEAM_ADDRESS_COLUMNS
        );

        let row: Option<TeamWithAddressRow> = sqlx::query_as(&query)
            .bind(id_filter)
            .bind(project_id_filter)
            .fetch_optional(executor)
            .await
            .map_err(AppError::from)?;

        // Constant-time comparison, see `select_by_token`.
        Ok(match row {
            Some(row) => {
                let team = row.to_domain();
                token_matches(&team.access_token, access_token).then_some(team)
            }
            None => {
                let _ = token_matches(&"0".repeat(access_token.len().min(256)), access_token);
                None
            }
        })
    }

    #[tracing::instrument(skip(self, executor, team_ids))]
    pub async fn select_by_ids_for_project<'e, E>(
        &self,
        executor: E,
        project_id_filter: &Uuid,
        team_ids: &Vec<Uuid>,
    ) -> Result<Vec<Team>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        // `&[Uuid]` binds to a Postgres `uuid[]`, matched against `= ANY(...)`,
        // so an empty slice yields an empty result set without a special case.
        let query = format!(
            "SELECT {}
             FROM team t
             LEFT JOIN person pp ON pp.team_id = t.id AND pp.is_primary
             WHERE t.project_id = $1 AND t.id = ANY($2)",
            TEAM_COLUMS
        );

        let rows: Vec<TeamEntity> = sqlx::query_as(&query)
            .bind(project_id_filter)
            .bind(team_ids)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)?;

        Ok(rows.iter().map(TeamEntity::to_domain).collect())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn delete<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        project_id_filter: &Uuid,
        user_id_filter: &str,
    ) -> Result<Uuid, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        // Returns the id of the team's address: the caller deletes that row in
        // the same transaction (nothing else references it).
        let address = sqlx::query_scalar::<_, Uuid>(
            "DELETE FROM team
             WHERE id = $1
               AND project_id IN (
                   SELECT id FROM project WHERE id = $2 AND user_id = $3
               )
             RETURNING address",
        )
        .bind(id_filter)
        .bind(project_id_filter)
        .bind(user_id_filter)
        .fetch_optional(executor)
        .await
        .map_err(AppError::from)?;

        address.ok_or_else(|| {
            AppError::team_not_found(*id_filter, user_id_filter.to_string(), *project_id_filter)
        })
    }

    /// Address ids of all teams of a project (to delete them together with
    /// the project, see `application::project::delete_project`).
    #[tracing::instrument(skip(self, executor))]
    pub async fn select_address_ids_for_project<'e, E>(
        &self,
        executor: E,
        project_id_filter: &Uuid,
    ) -> Result<Vec<Uuid>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar::<_, Uuid>("SELECT address FROM team WHERE project_id = $1")
            .bind(project_id_filter)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)
    }

    /// Updates the mutable participant/contact fields plus the address FK.
    /// Does not touch `status` — use `update_status_review` /
    /// `update_cancel` for status transitions.
    #[tracing::instrument(skip(self, executor, data))]
    pub async fn update_fields<'e, E>(&self, executor: E, data: &Team) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let team = TeamEntity::from_domain(data);

        let affected = sqlx::query(
            "WITH t AS (
                 UPDATE team
                 SET name = $1, edited = $2, address = $3, members = $4, status = $5,
                     adult_confirmed_at = $6
                 WHERE id = $7
                 RETURNING id
             )
             INSERT INTO person
                (id, team_id, is_primary, name, mail, phone, diets,
                 diets_consent_at, diets_consent_version, created, edited)
             SELECT gen_random_uuid(), t.id, true, COALESCE($8, $1), $9, $10, $11, $12, $13, $2, $2
             FROM t
             ON CONFLICT (team_id) WHERE is_primary DO UPDATE
             SET name = EXCLUDED.name, mail = EXCLUDED.mail, phone = EXCLUDED.phone,
                 diets = EXCLUDED.diets, diets_consent_at = EXCLUDED.diets_consent_at,
                 diets_consent_version = EXCLUDED.diets_consent_version,
                 edited = EXCLUDED.edited",
        )
        .bind(&team.name)
        .bind(team.edited)
        .bind(team.address)
        .bind(team.members)
        .bind(&team.status)
        .bind(team.adult_confirmed_at)
        .bind(team.id)
        .bind(&team.contact_name)
        .bind(&team.mail)
        .bind(&team.phone)
        .bind(&team.diets)
        .bind(team.diets_consent_at)
        .bind(&team.diets_consent_version)
        .execute(executor)
        .await
        .map_err(AppError::from)?
        .rows_affected();

        if affected == 0 {
            return Err(AppError::team_not_found(
                data.id,
                data.created_by_user.clone().unwrap_or_default(),
                data.project_id,
            ));
        }
        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn update_status_review<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let affected = sqlx::query("UPDATE team SET status = 'review' WHERE id = $1")
            .bind(id_filter)
            .execute(executor)
            .await
            .map_err(AppError::from)?
            .rows_affected();

        if affected == 0 {
            return Err(AppError::team_not_found(
                *id_filter,
                String::new(),
                Uuid::nil(),
            ));
        }
        Ok(())
    }

    /// Cancels the team and deletes ALL its personal data in the same statement: mail, phone,
    /// members, diets (with the consent record), the age confirmation, the verification state and
    /// the account the team registered with. What stays is what the organiser needs to know:
    /// the team name, that the team canceled and when. The address row is emptied separately.
    #[tracing::instrument(skip(self, executor))]
    pub async fn update_cancel<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        time: &DateTime<Utc>,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let affected = sqlx::query(
            "WITH gone AS (DELETE FROM person WHERE team_id = $2)
             UPDATE team SET status = 'canceled', canceled_at = $1, edited = $1,
                 cancel_reason = NULL, members = NULL, adult_confirmed_at = NULL,
                 email_verified_at = NULL, verify_secret_hash = NULL, created_by_user = NULL
             WHERE id = $2",
        )
        .bind(time)
        .bind(id_filter)
        .execute(executor)
        .await
        .map_err(AppError::from)?
        .rows_affected();

        if affected == 0 {
            return Err(AppError::team_not_found_by_token());
        }
        Ok(())
    }

    /// Stores (or, with `None`, deletes) the hash of the secret that is only part of the mail
    /// link. Only the hash is kept: the secret itself leaves the server in the mail.
    #[tracing::instrument(skip(self, executor, secret_hash))]
    pub async fn set_verify_secret_hash<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
        secret_hash: Option<&str>,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query("UPDATE team SET verify_secret_hash = $1 WHERE id = $2")
            .bind(secret_hash)
            .bind(team_id)
            .execute(executor)
            .await
            .map_err(AppError::from)?;
        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn select_verify_secret_hash<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
    ) -> Result<Option<String>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let hash: Option<Option<String>> =
            sqlx::query_scalar("SELECT verify_secret_hash FROM team WHERE id = $1")
                .bind(team_id)
                .fetch_optional(executor)
                .await
                .map_err(AppError::from)?;
        Ok(hash.flatten())
    }

    /// Marks the mail address as confirmed and burns the secret (it works only once).
    #[tracing::instrument(skip(self, executor))]
    pub async fn mark_email_verified<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
        time: &DateTime<Utc>,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query(
            "UPDATE team SET email_verified_at = $1, verify_secret_hash = NULL WHERE id = $2",
        )
        .bind(time)
        .bind(team_id)
        .execute(executor)
        .await
        .map_err(AppError::from)?;
        Ok(())
    }

    /// A different mail address is not confirmed yet: forget the confirmation and the secret.
    #[tracing::instrument(skip(self, executor))]
    pub async fn reset_email_verification<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query(
            "UPDATE team SET email_verified_at = NULL, verify_secret_hash = NULL WHERE id = $1",
        )
        .bind(team_id)
        .execute(executor)
        .await
        .map_err(AppError::from)?;
        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn increment_resend_count_by_token<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query(
            "UPDATE team
             SET verification_resend_count = verification_resend_count + 1
             WHERE id = $1",
        )
        .bind(team_id)
        .execute(executor)
        .await?;
        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn update_last_route_hash<'e, E>(
        &self,
        executor: E,
        team_id: &Uuid,
        new_hash: &str,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query("UPDATE team SET last_route_hash = $1 WHERE id = $2")
            .bind(new_hash)
            .bind(team_id)
            .execute(executor)
            .await
            .map_err(AppError::from)?;
        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn select_to_check_existinse<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        project_id_filter: &Uuid,
        user_id_filter: &str,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let team = sqlx::query(
            r#"
        SELECT 1
        FROM team t
        WHERE t.id = $1
          AND t.project_id = $2
          AND EXISTS (
              SELECT 1 FROM project
              WHERE id = $2 AND user_id = $3
          )
        FOR UPDATE OF t
        "#,
        )
        .bind(id_filter)
        .bind(project_id_filter)
        .bind(user_id_filter)
        .fetch_optional(executor)
        .await
        .map_err(AppError::from)?;

        if team.is_none() {
            return Err(AppError::team_not_found(
                *id_filter,
                user_id_filter.to_string(),
                *project_id_filter,
            ));
        }

        Ok(())
    }
}
