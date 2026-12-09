//! Automatic deletion of personal data (storage limitation, Art. 5 (1) e GDPR).
//!
//! The job runs in stages. Every stage is idempotent, works in small batches
//! (one transaction per project / per batch of rows) and can be tried out with
//! `RETENTION_DRY_RUN=true`: the same statements run, but the transaction is
//! rolled back and only the numbers are reported.
//!
//! | Stage | What | When |
//! |---|---|---|
//! | 1 | contact data of canceled teams, their mails and audit values | `canceled_team_days` after the cancellation |
//! | 2 | all participant data of a project: teams, notes, addresses, audit entries, mails, plan, registration link | `participant_data_days` after the event |
//! | 3 | the whole project (organiser data, designs, images, ...) | `project_days` after the later of event and last edit |
//! | 4 | mails: sent / failed / stuck | `outbox_*_days` |
//! | 5 | audit entries without a team | `orphan_audit_days` |
//! | 6 | the deletion log itself | 3 years |
//!
//! One run does not stop at the first error: a failing stage is reported and
//! the others still run, so a problem in one place never keeps data alive
//! elsewhere.

use sqlx::{PgConnection, Postgres, Transaction};

use crate::{
    application::project as project_app,
    domain::retention::RetentionPolicy,
    error::AppError,
    infrastructure::{
        Database,
        db::{
            EmailOutboxRepository, ProjectRepository,
            audit_log::AuditLogRepository,
            retention::{DueProject, MailStatus, RetentionRepository},
        },
    },
    telemetry::metrics::metrics,
};

/// Upper bound of batches per statement and run (protects against endless
/// loops if rows can not be deleted for some reason).
const MAX_ROUNDS: usize = 20;
const MAIL_BATCH: i64 = 1000;

#[derive(Debug, Default)]
pub struct RetentionReport {
    pub dry_run: bool,
    /// kind -> number of deleted (or, in a dry run, deletable) items
    pub amounts: Vec<(&'static str, u64)>,
    pub failed_stages: Vec<&'static str>,
}

impl RetentionReport {
    fn add(&mut self, kind: &'static str, amount: u64) {
        if amount == 0 {
            return;
        }
        match self.amounts.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, total)) => *total += amount,
            None => self.amounts.push((kind, amount)),
        }
    }

    pub fn total(&self) -> u64 {
        self.amounts.iter().map(|(_, n)| n).sum()
    }
}

/// A run in which at least one stage failed. The report of what the other
/// stages did is kept.
#[derive(Debug)]
pub struct RetentionError {
    pub report: RetentionReport,
    pub error: AppError,
}

/// Commits, or in a dry run rolls back.
async fn conclude(tx: Transaction<'_, Postgres>, policy: &RetentionPolicy) -> Result<(), AppError> {
    if policy.dry_run {
        tx.rollback().await?;
    } else {
        tx.commit().await?;
    }
    Ok(())
}

/// One complete run. Returns an error only if a stage failed; the report is
/// then still available through the log.
#[tracing::instrument(skip_all, fields(retention.dry_run = policy.dry_run))]
pub async fn run_once(
    db: &Database,
    policy: &RetentionPolicy,
) -> Result<RetentionReport, Box<RetentionError>> {
    let mut report = RetentionReport {
        dry_run: policy.dry_run,
        ..Default::default()
    };
    let mut last_error: Option<AppError> = None;

    macro_rules! stage {
        ($name:literal, $call:expr) => {
            if let Err(e) = $call.await {
                tracing::error!(retention.stage = $name, error = %e, "Retention stage failed");
                report.failed_stages.push($name);
                last_error = Some(e);
            }
        };
    }

    stage!(
        "canceled_teams",
        wipe_canceled_teams(db, policy, &mut report)
    );
    stage!(
        "participant_data",
        purge_participant_data(db, policy, &mut report)
    );
    stage!("projects", purge_projects(db, policy, &mut report));
    stage!("mails", purge_mails(db, policy, &mut report));
    stage!("orphan_audit", purge_orphan_audit(db, policy, &mut report));
    if !policy.dry_run {
        stage!("deletion_log", trim_log(db));
    }

    // Evidence and metrics (no personal data, no ids).
    let reason = if policy.dry_run {
        "retention_dry_run"
    } else {
        "retention"
    };
    for (kind, amount) in &report.amounts {
        if let Err(e) = RetentionRepository
            .log_deletion(&db.pool, kind, reason, *amount)
            .await
        {
            tracing::error!(error = %e, "The deletion log could not be written");
        }
        if !policy.dry_run {
            metrics()
                .retention_deleted
                .add(*amount, &[opentelemetry::KeyValue::new("kind", *kind)]);
        }
    }

    match last_error {
        Some(error) => Err(Box::new(RetentionError { report, error })),
        None => Ok(report),
    }
}

async fn trim_log(db: &Database) -> Result<(), AppError> {
    RetentionRepository.trim_deletion_log(&db.pool).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Stage 1: canceled teams
// ---------------------------------------------------------------------------

async fn wipe_canceled_teams(
    db: &Database,
    policy: &RetentionPolicy,
    report: &mut RetentionReport,
) -> Result<(), AppError> {
    let limit = policy.batch_size * 10;
    for _ in 0..MAX_ROUNDS {
        let mut tx = db.pool.begin().await?;
        let ids = RetentionRepository
            .wipe_canceled_teams(&mut *tx, policy.canceled_team_days, limit)
            .await?;
        if ids.is_empty() {
            break;
        }
        let mails = RetentionRepository
            .delete_mails_of_teams(&mut *tx, &ids)
            .await?;
        RetentionRepository
            .redact_audit_of_teams(&mut *tx, &ids)
            .await?;
        conclude(tx, policy).await?;

        report.add("canceled_team_contact_data", ids.len() as u64);
        report.add("mails_of_canceled_teams", mails);
        if policy.dry_run || (ids.len() as i64) < limit {
            break;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Stage 2: participant data after the event
// ---------------------------------------------------------------------------

/// Deletes everything about the participants of one project. The caller owns
/// the transaction. Returns (teams, mails, audit entries).
pub async fn erase_participants_of_project(
    conn: &mut PgConnection,
    project: &DueProject,
) -> Result<(u64, u64, u64), AppError> {
    // Serializes against concurrent registrations and edits. A project that
    // was deleted in the meantime is not an error here.
    match ProjectRepository
        .lock_for_owner(&mut *conn, &project.id, &project.user_id)
        .await
    {
        Ok(()) => {}
        Err(AppError::ProjectNotFound(_)) => return Ok((0, 0, 0)),
        Err(e) => return Err(e),
    }

    let audit = AuditLogRepository
        .delete_for_project(&mut *conn, &project.id)
        .await?;
    let mails = EmailOutboxRepository
        .delete_for_project(&mut *conn, &project.id)
        .await?;
    // notes cascade with the team
    let addresses = RetentionRepository
        .delete_teams_of_project(&mut *conn, &project.id)
        .await?;
    RetentionRepository
        .delete_addresses(&mut *conn, &addresses)
        .await?;
    RetentionRepository
        .delete_plan_and_share(&mut *conn, &project.id)
        .await?;
    Ok((addresses.len() as u64, mails, audit))
}

async fn purge_participant_data(
    db: &Database,
    policy: &RetentionPolicy,
    report: &mut RetentionReport,
) -> Result<(), AppError> {
    let due = RetentionRepository
        .projects_with_expired_participant_data(
            &db.pool,
            policy.participant_data_days,
            policy.participant_max_age_days,
            policy.batch_size,
        )
        .await?;

    let mut failed = None;
    for project in due {
        let result = async {
            let mut tx = db.pool.begin().await?;
            let counts = erase_participants_of_project(&mut tx, &project).await?;
            conclude(tx, policy).await?;
            Ok::<_, AppError>(counts)
        }
        .await;
        match result {
            Ok((teams, mails, audit)) => {
                report.add("participant_teams", teams);
                report.add("participant_mails", mails);
                report.add("participant_audit_entries", audit);
                report.add("participant_projects_processed", 1);
            }
            Err(e) => {
                // one broken project must not block the others
                tracing::warn!(project.id = %project.id, error = %e, "Participant data of a project could not be deleted");
                failed = Some(e);
            }
        }
    }
    failed.map_or(Ok(()), Err)
}

// ---------------------------------------------------------------------------
// Stage 3: whole projects
// ---------------------------------------------------------------------------

async fn purge_projects(
    db: &Database,
    policy: &RetentionPolicy,
    report: &mut RetentionReport,
) -> Result<(), AppError> {
    let due = RetentionRepository
        .projects_with_expired_retention(&db.pool, policy.project_days, policy.batch_size)
        .await?;

    if policy.dry_run {
        report.add("projects", due.len() as u64);
        return Ok(());
    }

    let mut owned = db.clone();
    let mut failed = None;
    for project in due {
        // the same code path as the deletion by the owner
        match project_app::delete_project(&mut owned, &project.id, &project.user_id).await {
            Ok(()) => report.add("projects", 1),
            Err(AppError::ProjectNotFound(_)) => {}
            Err(e) => {
                tracing::warn!(project.id = %project.id, error = %e, "A project could not be deleted");
                failed = Some(e);
            }
        }
    }
    failed.map_or(Ok(()), Err)
}

// ---------------------------------------------------------------------------
// Stage 4 and 5: mails and orphaned audit entries
// ---------------------------------------------------------------------------

async fn purge_mails(
    db: &Database,
    policy: &RetentionPolicy,
    report: &mut RetentionReport,
) -> Result<(), AppError> {
    let jobs = [
        (MailStatus::Sent, policy.outbox_sent_days, "mails_sent"),
        (
            MailStatus::Failed,
            policy.outbox_failed_days,
            "mails_failed",
        ),
        (
            MailStatus::Pending,
            policy.outbox_pending_days,
            "mails_stuck",
        ),
    ];
    for (status, days, kind) in jobs {
        for _ in 0..MAX_ROUNDS {
            let mut tx = db.pool.begin().await?;
            let deleted = RetentionRepository
                .delete_old_mails(&mut *tx, status, days, MAIL_BATCH)
                .await?;
            conclude(tx, policy).await?;
            report.add(kind, deleted);
            if policy.dry_run || (deleted as i64) < MAIL_BATCH {
                break;
            }
        }
    }
    Ok(())
}

async fn purge_orphan_audit(
    db: &Database,
    policy: &RetentionPolicy,
    report: &mut RetentionReport,
) -> Result<(), AppError> {
    for _ in 0..MAX_ROUNDS {
        let mut tx = db.pool.begin().await?;
        let deleted = RetentionRepository
            .delete_orphan_audit(&mut *tx, policy.orphan_audit_days, MAIL_BATCH)
            .await?;
        conclude(tx, policy).await?;
        report.add("orphan_audit_entries", deleted);
        if policy.dry_run || (deleted as i64) < MAIL_BATCH {
            break;
        }
    }
    Ok(())
}
