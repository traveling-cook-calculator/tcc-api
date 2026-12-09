//! Background jobs: one runner, so that every job is scheduled, locked,
//! traced and measured in the same way.
//!
//! * Every instance runs every job loop; a PostgreSQL advisory lock lets only
//!   one instance do the work of a run (the others skip it).
//! * One run = one span `job.run` (attribute `job.name`) and the metrics
//!   `tcc.job.runs{job.name,outcome}` / `tcc.job.duration{job.name}`.
//! * The loops stop when the shutdown signal fires.

use std::{
    future::Future,
    time::{Duration, Instant},
};

use opentelemetry::KeyValue;
use tokio::sync::watch;
use tracing::Instrument;

use crate::{
    application::{design as design_app, retention},
    config::Config,
    error::AppError,
    infrastructure::Database,
    telemetry::metrics::metrics,
};

/// Advisory lock ids (the design image GC uses its own id in its module).
const RETENTION_LOCK_ID: i64 = 0x7CC_0001;

pub enum Outcome {
    Done,
    /// Another instance holds the lock.
    Skipped,
}

/// Runs `job` once while holding the advisory lock `lock_id` on a dedicated
/// connection (session lock: it is released when the connection ends, also
/// if the process dies).
async fn run_exclusive<F, Fut>(db: &Database, lock_id: i64, job: F) -> Result<Outcome, AppError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<(), AppError>>,
{
    let mut conn = db.pool.acquire().await?;
    let got: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(lock_id)
        .fetch_one(&mut *conn)
        .await?;
    if !got {
        return Ok(Outcome::Skipped);
    }
    let result = job().await;
    // If the unlock fails the connection is closed instead of returned to
    // the pool, which releases the lock as well.
    if sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(lock_id)
        .execute(&mut *conn)
        .await
        .is_err()
    {
        conn.close_on_drop();
    }
    result.map(|_| Outcome::Done)
}

/// Starts a loop that calls `run` every `interval` until shutdown.
fn spawn_loop<F, Fut>(
    name: &'static str,
    interval: Duration,
    mut shutdown: watch::Receiver<bool>,
    run: F,
) where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = Result<Outcome, AppError>> + Send + 'static,
{
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = ticker.tick() => {}
                _ = shutdown.changed() => break,
            }
            let started = Instant::now();
            let span = tracing::info_span!("job.run", job.name = name, otel.kind = "internal");
            let result = run().instrument(span.clone()).await;
            let outcome = match &result {
                Ok(Outcome::Done) => "ok",
                Ok(Outcome::Skipped) => "skipped",
                Err(e) => {
                    span.in_scope(|| tracing::error!(event.name = "job.failed", job.name = name, error = %e, "Job failed"));
                    "error"
                }
            };
            let attrs = [
                KeyValue::new("job.name", name),
                KeyValue::new("outcome", outcome),
            ];
            metrics().job_runs.add(1, &attrs);
            if outcome != "skipped" {
                metrics().job_duration.record(
                    started.elapsed().as_secs_f64(),
                    &[KeyValue::new("job.name", name)],
                );
            }
        }
    });
}

/// Starts all background jobs.
pub fn spawn_all(
    config: &Config,
    db: Database,
    limits: crate::api::DesignLimits,
    shutdown: watch::Receiver<bool>,
) {
    // --- Design images: uploads that no design references ------------------
    {
        let db = db.clone();
        spawn_loop(
            "design_image_gc",
            Duration::from_secs(10 * 60),
            shutdown.clone(),
            move || {
                let db = db.clone();
                let limits = limits.clone();
                async move {
                    limits.cleanup(); // local rate limit counters, every instance
                    let images = design_app::run_garbage_collection(&db).await?;
                    if images > 0 {
                        tracing::info!(images, "Garbage collection finished");
                    }
                    Ok(Outcome::Done)
                }
            },
        );
    }

    // --- Retention: automatic deletion of personal data --------------------
    let policy = config.retention.clone();
    if !policy.enabled {
        tracing::warn!("Retention job is disabled (RETENTION_ENABLED=false)");
        return;
    }
    tracing::info!(
        retention.dry_run = policy.dry_run,
        retention.participant_data_days = policy.participant_data_days,
        retention.participant_max_age_days = policy.participant_max_age_days,
        retention.project_days = policy.project_days,
        retention.canceled_team_days = policy.canceled_team_days,
        "Retention job enabled"
    );
    let interval = Duration::from_secs(policy.interval_secs);
    spawn_loop("retention", interval, shutdown, move || {
        let db = db.clone();
        let policy = policy.clone();
        async move {
            run_exclusive(&db, RETENTION_LOCK_ID, || async {
                match retention::run_once(&db, &policy).await {
                    Ok(report) => {
                        log_report(&report);
                        Ok(())
                    }
                    Err(failure) => {
                        log_report(&failure.report);
                        Err(failure.error)
                    }
                }
            })
            .await
        }
    });
}

fn log_report(report: &retention::RetentionReport) {
    if report.total() == 0 && report.failed_stages.is_empty() {
        tracing::debug!("Retention run: nothing to delete");
        return;
    }
    // Only kinds and numbers: no personal data and no ids.
    let summary = report
        .amounts
        .iter()
        .map(|(k, n)| format!("{k}={n}"))
        .collect::<Vec<_>>()
        .join(",");
    tracing::info!(
        event.name = "retention.run",
        retention.dry_run = report.dry_run,
        retention.summary = %summary,
        retention.failed_stages = report.failed_stages.len(),
        "Retention run finished"
    );
}
