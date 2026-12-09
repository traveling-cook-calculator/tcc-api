use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::prelude::FromRow;
use uuid::Uuid;

use crate::domain::mail::{EmailOutbox, EmailStatus, EmailType};
use crate::error::AppError;

pub struct EmailOutboxRepository;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "email_type", rename_all = "snake_case")]
enum EmailTypeEntity {
    Invitation,
    RouteUpdate,
    AdminNotification,
    PersonInvitation,
}

impl EmailTypeEntity {
    fn from_domain(email_type: EmailType) -> Self {
        match email_type {
            EmailType::Invitation => EmailTypeEntity::Invitation,
            EmailType::RouteUpdate => EmailTypeEntity::RouteUpdate,
            EmailType::AdminNotification => EmailTypeEntity::AdminNotification,
            EmailType::PersonInvitation => EmailTypeEntity::PersonInvitation,
        }
    }

    fn to_domain(self) -> EmailType {
        match self {
            EmailTypeEntity::Invitation => EmailType::Invitation,
            EmailTypeEntity::RouteUpdate => EmailType::RouteUpdate,
            EmailTypeEntity::AdminNotification => EmailType::AdminNotification,
            EmailTypeEntity::PersonInvitation => EmailType::PersonInvitation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "email_status", rename_all = "snake_case")]
enum EmailStatusEntity {
    Pending,
    Sent,
    Failed,
}

impl EmailStatusEntity {
    fn to_domain(self) -> EmailStatus {
        match self {
            EmailStatusEntity::Pending => EmailStatus::Pending,
            EmailStatusEntity::Sent => EmailStatus::Sent,
            EmailStatusEntity::Failed => EmailStatus::Failed,
        }
    }
}

#[derive(Debug, Clone, FromRow)]
struct EmailOutboxEntity {
    id: Uuid,
    team_id: Option<Uuid>,
    recipient_email: String,
    email_type: EmailTypeEntity,
    context: serde_json::Value,
    status: EmailStatusEntity,
    attempts: i32,
    last_error: Option<String>,
    next_attempt_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
    sent_at: Option<DateTime<Utc>>,
}

impl EmailOutboxEntity {
    fn to_domain(&self) -> EmailOutbox {
        EmailOutbox {
            id: self.id,
            team_id: self.team_id,
            recipient_email: self.recipient_email.clone(),
            email_type: self.email_type.to_domain(),
            context: self.context.clone(),
            status: self.status.to_domain(),
            attempts: self.attempts,
            last_error: self.last_error.clone(),
            next_attempt_at: self.next_attempt_at,
            created_at: self.created_at,
            sent_at: self.sent_at,
        }
    }
}

impl EmailOutboxRepository {
    #[tracing::instrument(skip(self, executor, context, recipient_email))]
    pub async fn insert<'e, E, T: Serialize>(
        &self,
        executor: E,
        team_id: &Uuid,
        recipient_email: &str,
        email_type: EmailType,
        context: &T,
        time: &DateTime<Utc>,
    ) -> Result<(), AppError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Postgres>,
    {
        sqlx::query(
            "INSERT INTO email_outbox
                (id, team_id, recipient_email, email_type, context, status,
                 attempts, next_attempt_at, created_at)
             VALUES ($1, $6, $2, $3, $4, 'pending', 0, $5, $5)",
        )
        .bind(Uuid::new_v4())
        .bind(recipient_email)
        .bind(EmailTypeEntity::from_domain(email_type))
        .bind(sqlx::types::Json(context))
        .bind(time)
        .bind(team_id)
        .execute(executor)
        .await
        .map_err(AppError::from)?;
        Ok(())
    }

    /// Number of invitation mails that were queued for this address since
    /// `since` (case-insensitive). The registration is public: without a cap
    /// anybody could use it to flood a third person's mailbox.
    #[tracing::instrument(skip(self, executor, recipient_email))]
    pub async fn count_recent_invitations<'e, E>(
        &self,
        executor: E,
        recipient_email: &str,
        since: &DateTime<Utc>,
    ) -> Result<i64, AppError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Postgres>,
    {
        sqlx::query_scalar(
            "SELECT count(*) FROM email_outbox
             WHERE lower(recipient_email) = lower($1)
               AND email_type::text = 'invitation'
               AND created_at > $2",
        )
        .bind(recipient_email)
        .bind(since)
        .fetch_one(executor)
        .await
        .map_err(AppError::from)
    }

    /// Drops one row (its team is gone, nobody to write to).
    pub async fn delete_by_id<'e, E>(&self, executor: E, id: &Uuid) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query("DELETE FROM email_outbox WHERE id = $1")
            .bind(id)
            .execute(executor)
            .await
            .map_err(AppError::from)?;
        Ok(())
    }

    /// Mails that are waiting (for the queue-depth metric).
    pub async fn count_pending<'e, E>(&self, executor: E) -> Result<i64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar("SELECT count(*) FROM email_outbox WHERE status = 'pending'")
            .fetch_one(executor)
            .await
            .map_err(AppError::from)
    }

    /// Deletes all queued and sent mails of one team (recipient addresses are
    /// personal data and the invitation context holds the team token).
    #[tracing::instrument(skip(self, executor))]
    pub async fn delete_for_team<'e, E>(&self, executor: E, team_id: &Uuid) -> Result<u64, AppError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Postgres>,
    {
        sqlx::query("DELETE FROM email_outbox WHERE team_id = $1")
            .bind(team_id)
            .execute(executor)
            .await
            .map_err(AppError::from)
            .map(|r| r.rows_affected())
    }

    /// Deletes all mails of all teams of a project.
    #[tracing::instrument(skip(self, executor))]
    pub async fn delete_for_project<'e, E>(
        &self,
        executor: E,
        project_id: &Uuid,
    ) -> Result<u64, AppError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Postgres>,
    {
        sqlx::query(
            "DELETE FROM email_outbox
             WHERE team_id IN (SELECT id FROM team WHERE project_id = $1)",
        )
        .bind(project_id)
        .execute(executor)
        .await
        .map_err(AppError::from)
        .map(|r| r.rows_affected())
    }

    /// Claims up to `batch_size` due entries in a single atomic statement.
    /// Sets `next_attempt_at` immediately to "now + lease duration" (lease
    /// mechanism, see `email_worker.rs`) and increments `attempts`.
    /// `status` remains `'pending'` until the actual delivery attempt is
    /// completed.
    #[tracing::instrument(skip(self, executor))]
    pub async fn claim_pending<'e, E>(
        &self,
        executor: E,
        batch_size: i64,
        lease_seconds: i64,
    ) -> Result<Vec<EmailOutbox>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_as::<_, EmailOutboxEntity>(
            "WITH claimed AS (
                SELECT id FROM email_outbox
                WHERE status = 'pending' AND next_attempt_at <= now()
                ORDER BY next_attempt_at ASC
                LIMIT $1
                FOR UPDATE SKIP LOCKED
             )
             UPDATE email_outbox
             SET attempts = attempts + 1,
                 next_attempt_at = now() + make_interval(secs => $2::double precision)
             FROM claimed
             WHERE email_outbox.id = claimed.id
             RETURNING email_outbox.id, email_outbox.team_id, email_outbox.recipient_email,
                       email_outbox.email_type, email_outbox.context, email_outbox.status,
                       email_outbox.attempts, email_outbox.last_error,
                       email_outbox.next_attempt_at, email_outbox.created_at, email_outbox.sent_at",
        )
        .bind(batch_size)
        .bind(lease_seconds as f64)
        .fetch_all(executor)
        .await
        .map_err(AppError::from)
        .map(|rows| rows.iter().map(EmailOutboxEntity::to_domain).collect())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn complete_success<'e, E>(
        &self,
        executor: E,
        id: &Uuid,
        time: &DateTime<Utc>,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query(
            "UPDATE email_outbox
             SET status = 'sent', sent_at = $1, last_error = NULL,
                 -- the mail is out: the team token and the confirmation secret are not needed
                 -- in the table any more
                 context = context - 'access_token' - 'verify_secret'
             WHERE id = $2",
        )
        .bind(time)
        .bind(id)
        .execute(executor)
        .await
        .map_err(AppError::from)?;
        Ok(())
    }

    /// On reaching `max_attempts`: permanently `'failed'`. Otherwise: record
    /// the error and reschedule via backoff — `status` remains `'pending'`
    /// (as set during the claim).
    #[tracing::instrument(skip(self, executor, error_message))]
    pub async fn complete_failure<'e, E>(
        &self,
        executor: E,
        id: &Uuid,
        error_message: &str,
        attempts: i32,
        max_attempts: i32,
        backoff_seconds: i64,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        if attempts >= max_attempts {
            sqlx::query("UPDATE email_outbox SET status = 'failed', last_error = $1 WHERE id = $2")
                .bind(error_message)
                .bind(id)
                .execute(executor)
                .await
                .map_err(AppError::from)?;
        } else {
            sqlx::query(
                "UPDATE email_outbox
                 SET last_error = $1,
                     next_attempt_at = now() + make_interval(secs => $2::double precision)
                 WHERE id = $3",
            )
            .bind(error_message)
            .bind(backoff_seconds as f64)
            .bind(id)
            .execute(executor)
            .await
            .map_err(AppError::from)?;
        }
        Ok(())
    }
}
