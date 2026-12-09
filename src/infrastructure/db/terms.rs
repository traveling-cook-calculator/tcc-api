//! Acceptance of the terms of use by organisers. The terms contain the data processing
//! agreement (Art. 28 GDPR), so the acceptance is stored with version and time as proof.

use chrono::{DateTime, Utc};

use crate::error::AppError;

pub struct TermsRepository;

impl TermsRepository {
    #[tracing::instrument(skip(self, executor))]
    pub async fn is_accepted<'e, E>(
        &self,
        executor: E,
        user_id: &str,
        version: &str,
    ) -> Result<bool, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM account_terms WHERE user_id = $1 AND version = $2)",
        )
        .bind(user_id)
        .bind(version)
        .fetch_one(executor)
        .await
        .map_err(AppError::from)
    }

    /// Idempotent: accepting the same version twice keeps the first time.
    #[tracing::instrument(skip(self, executor))]
    pub async fn accept<'e, E>(
        &self,
        executor: E,
        user_id: &str,
        version: &str,
        time: &DateTime<Utc>,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query(
            "INSERT INTO account_terms (user_id, version, accepted_at) VALUES ($1, $2, $3)
             ON CONFLICT (user_id, version) DO NOTHING",
        )
        .bind(user_id)
        .bind(version)
        .bind(time)
        .execute(executor)
        .await
        .map_err(AppError::from)?;
        Ok(())
    }

    /// All acceptances of a user (for the data export, Art. 15 GDPR).
    #[tracing::instrument(skip(self, executor))]
    pub async fn select_for_user<'e, E>(
        &self,
        executor: E,
        user_id: &str,
    ) -> Result<Vec<(String, DateTime<Utc>)>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_as::<_, (String, DateTime<Utc>)>(
            "SELECT version, accepted_at FROM account_terms WHERE user_id = $1 ORDER BY accepted_at",
        )
        .bind(user_id)
        .fetch_all(executor)
        .await
        .map_err(AppError::from)
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn delete_for_user<'e, E>(&self, executor: E, user_id: &str) -> Result<u64, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query("DELETE FROM account_terms WHERE user_id = $1")
            .bind(user_id)
            .execute(executor)
            .await
            .map_err(AppError::from)
            .map(|r| r.rows_affected())
    }
}
