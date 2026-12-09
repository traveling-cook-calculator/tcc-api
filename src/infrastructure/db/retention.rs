//! Queries of the retention job and of the data subject requests.
//!
//! Every statement that selects work takes a limit, so a run never locks or
//! deletes an unbounded number of rows. Statements are idempotent: running a
//! stage twice does nothing the second time.

use uuid::Uuid;

use crate::error::AppError;

pub struct RetentionRepository;

/// A project that is due, together with its owner (the existing repository
/// functions are scoped by owner).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DueProject {
    pub id: Uuid,
    pub user_id: String,
}

impl RetentionRepository {
    /// Projects whose event is more than `days` ago and that still hold
    /// participant data (teams, registration link or plan). Also due: projects with a team
    /// that registered more than `max_age_days` ago, whatever the event date says.
    #[tracing::instrument(skip(self, executor))]
    pub async fn projects_with_expired_participant_data<'e, E>(
        &self,
        executor: E,
        days: i64,
        max_age_days: i64,
        limit: i64,
    ) -> Result<Vec<DueProject>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_as::<_, DueProject>(
            "SELECT p.id, p.user_id FROM project p
             WHERE (p.occur < now() - make_interval(days => $1::int)
                    OR EXISTS (SELECT 1 FROM team o WHERE o.project_id = p.id
                                 AND o.created < now() - make_interval(days => $2::int)))
               AND (EXISTS (SELECT 1 FROM team t WHERE t.project_id = p.id)
                    OR EXISTS (SELECT 1 FROM share s WHERE s.id = p.id)
                    OR EXISTS (SELECT 1 FROM plan pl WHERE pl.id = p.id))
             ORDER BY p.occur
             LIMIT $3",
        )
        .bind(days)
        .bind(max_age_days)
        .bind(limit)
        .fetch_all(executor)
        .await
        .map_err(AppError::from)
    }

    /// Projects that have not been touched (event date and last edit) for
    /// `days`.
    #[tracing::instrument(skip(self, executor))]
    pub async fn projects_with_expired_retention<'e, E>(
        &self,
        executor: E,
        days: i64,
        limit: i64,
    ) -> Result<Vec<DueProject>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_as::<_, DueProject>(
            "SELECT p.id, p.user_id FROM project p
             WHERE GREATEST(p.occur, p.edited) < now() - make_interval(days => $1::int)
             ORDER BY GREATEST(p.occur, p.edited)
             LIMIT $2",
        )
        .bind(days)
        .bind(limit)
        .fetch_all(executor)
        .await
        .map_err(AppError::from)
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn project_ids_of_user<'e, E>(
        &self,
        executor: E,
        user_id: &str,
    ) -> Result<Vec<Uuid>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM project WHERE user_id = $1 ORDER BY created")
            .bind(user_id)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)
    }

    /// Deletes all teams of a project (their notes cascade) and returns the
    /// ids of the addresses that belonged to them. The caller deletes those
    /// in the same transaction.
    #[tracing::instrument(skip(self, executor))]
    pub async fn delete_teams_of_project<'e, E>(
        &self,
        executor: E,
        project_id: &Uuid,
    ) -> Result<Vec<Uuid>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar::<_, Uuid>("DELETE FROM team WHERE project_id = $1 RETURNING address")
            .bind(project_id)
            .fetch_all(executor)
            .await
            .map_err(AppError::from)
    }

    /// Closes the registration (share configuration) and drops the plan of a
    /// project. Plain deletes by project id: nothing to report if they do not
    /// exist.
    #[tracing::instrument(skip(self, conn))]
    pub async fn delete_plan_and_share(
        &self,
        conn: &mut sqlx::PgConnection,
        project_id: &Uuid,
    ) -> Result<u64, AppError> {
        let plan = sqlx::query("DELETE FROM plan WHERE id = $1")
            .bind(project_id)
            .execute(&mut *conn)
            .await
            .map_err(AppError::from)?
            .rows_affected();
        let share = sqlx::query("DELETE FROM share WHERE id = $1")
            .bind(project_id)
            .execute(&mut *conn)
            .await
            .map_err(AppError::from)?
            .rows_affected();
        Ok(plan + share)
    }

    #[tracing::instrument(skip(self, executor, ids))]
    pub async fn delete_addresses<'e, E>(&self, executor: E, ids: &[Uuid]) -> Result<u64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        if ids.is_empty() {
            return Ok(0);
        }
        sqlx::query("DELETE FROM address WHERE id = ANY($1)")
            .bind(ids)
            .execute(executor)
            .await
            .map_err(AppError::from)
            .map(|r| r.rows_affected())
    }

    /// Wipes the contact data of canceled teams that were canceled more than
    /// `days` ago. Returns the ids so that the mails and audit values of
    /// those teams can be cleaned in the same transaction.
    #[tracing::instrument(skip(self, executor))]
    pub async fn wipe_canceled_teams<'e, E>(
        &self,
        executor: E,
        days: i64,
        limit: i64,
    ) -> Result<Vec<Uuid>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar::<_, Uuid>(
            "WITH due AS (
                 SELECT id FROM team
                 WHERE status = 'canceled'
                   AND canceled_at < now() - make_interval(days => $1::int)
                   AND (cancel_reason IS NOT NULL
                        OR EXISTS (SELECT 1 FROM person p WHERE p.team_id = team.id))
                 ORDER BY canceled_at
                 LIMIT $2
                 FOR UPDATE SKIP LOCKED
             ),
             gone AS (DELETE FROM person WHERE team_id IN (SELECT id FROM due))
             UPDATE team SET cancel_reason = NULL
             WHERE id IN (SELECT id FROM due)
             RETURNING id",
        )
        .bind(days)
        .bind(limit)
        .fetch_all(executor)
        .await
        .map_err(AppError::from)
    }

    #[tracing::instrument(skip(self, executor, team_ids))]
    pub async fn delete_mails_of_teams<'e, E>(
        &self,
        executor: E,
        team_ids: &[Uuid],
    ) -> Result<u64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        if team_ids.is_empty() {
            return Ok(0);
        }
        sqlx::query("DELETE FROM email_outbox WHERE team_id = ANY($1)")
            .bind(team_ids)
            .execute(executor)
            .await
            .map_err(AppError::from)
            .map(|r| r.rows_affected())
    }

    /// Replaces the old and new values in the audit entries of the teams
    /// (`changed_fields`: `[field, old, new]`) by a marker. The field names,
    /// the action and the time stay, so it remains visible THAT something was
    /// changed, but not WHAT the personal data was.
    #[tracing::instrument(skip(self, executor, team_ids))]
    pub async fn redact_audit_of_teams<'e, E>(
        &self,
        executor: E,
        team_ids: &[Uuid],
    ) -> Result<u64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        if team_ids.is_empty() {
            return Ok(0);
        }
        sqlx::query(
            "UPDATE team_audit_log
             SET changes = jsonb_build_object(
                 'changed_fields',
                 COALESCE(
                     (SELECT jsonb_agg(
                                 jsonb_build_array(e -> 0, '\"[redacted]\"'::jsonb, '\"[redacted]\"'::jsonb))
                      FROM jsonb_array_elements(changes -> 'changed_fields') e),
                     '[]'::jsonb))
             WHERE team_id = ANY($1) AND action = 'updated'",
        )
        .bind(team_ids)
        .execute(executor)
        .await
        .map_err(AppError::from)
        .map(|r| r.rows_affected())
    }

    /// Mails that are done (`sent`/`failed`) or stuck (`pending`) for longer
    /// than `days`. `status` is a fixed value chosen by the caller, never user
    /// input.
    #[tracing::instrument(skip(self, executor))]
    pub async fn delete_old_mails<'e, E>(
        &self,
        executor: E,
        status: MailStatus,
        days: i64,
        limit: i64,
    ) -> Result<u64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let query = match status {
            MailStatus::Sent => {
                "DELETE FROM email_outbox WHERE id IN (
                     SELECT id FROM email_outbox
                     WHERE status = 'sent'
                       AND COALESCE(sent_at, created_at) < now() - make_interval(days => $1::int)
                     LIMIT $2 FOR UPDATE SKIP LOCKED)"
            }
            MailStatus::Failed => {
                "DELETE FROM email_outbox WHERE id IN (
                     SELECT id FROM email_outbox
                     WHERE status = 'failed'
                       AND created_at < now() - make_interval(days => $1::int)
                     LIMIT $2 FOR UPDATE SKIP LOCKED)"
            }
            MailStatus::Pending => {
                "DELETE FROM email_outbox WHERE id IN (
                     SELECT id FROM email_outbox
                     WHERE status = 'pending'
                       AND created_at < now() - make_interval(days => $1::int)
                     LIMIT $2 FOR UPDATE SKIP LOCKED)"
            }
        };
        sqlx::query(query)
            .bind(days)
            .bind(limit)
            .execute(executor)
            .await
            .map_err(AppError::from)
            .map(|r| r.rows_affected())
    }

    /// Audit entries whose team no longer exists, older than `days`.
    #[tracing::instrument(skip(self, executor))]
    pub async fn delete_orphan_audit<'e, E>(
        &self,
        executor: E,
        days: i64,
        limit: i64,
    ) -> Result<u64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query(
            "DELETE FROM team_audit_log WHERE id IN (
                 SELECT a.id FROM team_audit_log a
                 WHERE a.created_at < now() - make_interval(days => $1::int)
                   AND NOT EXISTS (SELECT 1 FROM team t WHERE t.id = a.team_id)
                 LIMIT $2 FOR UPDATE SKIP LOCKED)",
        )
        .bind(days)
        .bind(limit)
        .execute(executor)
        .await
        .map_err(AppError::from)
        .map(|r| r.rows_affected())
    }

    /// The deletion log itself is kept for three years, then it is trimmed.
    #[tracing::instrument(skip(self, executor))]
    pub async fn trim_deletion_log<'e, E>(&self, executor: E) -> Result<u64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query("DELETE FROM deletion_log WHERE created_at < now() - interval '3 years'")
            .execute(executor)
            .await
            .map_err(AppError::from)
            .map(|r| r.rows_affected())
    }

    /// Writes one line of the deletion log (no personal data, no ids).
    #[tracing::instrument(skip(self, executor))]
    pub async fn log_deletion<'e, E>(
        &self,
        executor: E,
        kind: &str,
        reason: &str,
        amount: u64,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query("INSERT INTO deletion_log (kind, reason, amount) VALUES ($1, $2, $3)")
            .bind(kind)
            .bind(reason)
            .bind(i32::try_from(amount).unwrap_or(i32::MAX))
            .execute(executor)
            .await
            .map_err(AppError::from)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub enum MailStatus {
    Sent,
    Failed,
    Pending,
}
