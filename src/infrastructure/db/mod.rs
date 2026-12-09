pub mod address;
pub mod audit_log;
pub mod course;
pub mod design;
pub mod email_outbox;
pub mod models;
pub mod note;
pub mod person;
pub mod plan;
pub mod point;
pub mod project;
pub mod retention;
pub mod sharing;
pub mod team;
pub mod terms;

pub use course::CourseRepository;
pub use email_outbox::EmailOutboxRepository;
pub use note::NoteRepository;
pub use project::ProjectRepository;

use std::{str::FromStr, time::Duration};

use sqlx::{
    ConnectOptions,
    postgres::{PgConnectOptions, PgPool, PgPoolOptions},
};
use tracing::info;

use crate::error::AppError;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

#[derive(Clone)]
pub struct Database {
    pub pool: PgPool,
}

/// Limits of the connection pool. They protect the database from the service
/// and the service from a slow database.
#[derive(Debug, Clone)]
pub struct PoolSettings {
    pub max_connections: u32,
    /// How long a request waits for a free connection before it fails fast
    /// (503) instead of piling up.
    pub acquire_timeout: Duration,
    /// A single statement is cancelled by the database after this time.
    pub statement_timeout: Duration,
}

impl Default for PoolSettings {
    fn default() -> Self {
        PoolSettings {
            max_connections: 10,
            acquire_timeout: Duration::from_secs(5),
            statement_timeout: Duration::from_secs(15),
        }
    }
}

impl Database {
    pub async fn new(database_url: &str) -> Result<Self, AppError> {
        Self::connect(database_url, PoolSettings::default()).await
    }

    pub async fn connect(database_url: &str, settings: PoolSettings) -> Result<Self, AppError> {
        let options = PgConnectOptions::from_str(database_url)
            .map_err(AppError::from)?
            // Statements are not logged (they would show up in every trace),
            // slow ones are: a hint for missing indexes. Bind values are never
            // part of the log line.
            .log_statements(log::LevelFilter::Off)
            .log_slow_statements(log::LevelFilter::Warn, Duration::from_secs(1));

        // Migrations run on their own connection without the statement
        // timeout: a schema change may legitimately take longer.
        {
            let migration_pool = PgPoolOptions::new()
                .max_connections(1)
                .connect_with(options.clone())
                .await
                .map_err(AppError::from)?;
            MIGRATOR
                .run(&migration_pool)
                .await
                .map_err(|e| AppError::internal_error(anyhow::anyhow!(e)))?;
            migration_pool.close().await;
        }
        info!("Database migrations are up to date.");

        let statement_timeout_ms = settings.statement_timeout.as_millis() as u64;
        let pool = PgPoolOptions::new()
            .max_connections(settings.max_connections)
            .acquire_timeout(settings.acquire_timeout)
            .idle_timeout(Duration::from_secs(600))
            .max_lifetime(Duration::from_secs(1800))
            .after_connect(move |conn, _meta| {
                Box::pin(async move {
                    sqlx::query(&format!("SET statement_timeout = {statement_timeout_ms}"))
                        .execute(&mut *conn)
                        .await?;
                    // a client that vanishes in an open transaction must not
                    // hold locks forever
                    sqlx::query("SET idle_in_transaction_session_timeout = 60000")
                        .execute(&mut *conn)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(options)
            .await
            .map_err(AppError::from)?;

        Ok(Database { pool })
    }

    pub async fn health_check(&self) -> Result<(), AppError> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .map_err(AppError::from)?;
        Ok(())
    }
}
