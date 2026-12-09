//! Background worker that processes the `email_outbox`: mails are not sent
//! inside the request, the handlers only record that a mail is intended (in the
//! same transaction as the change that caused it). This worker periodically
//! claims due entries and sends them via SMTP.
//!
//! # Claim mechanism
//! Claiming happens in one atomic statement (`FOR UPDATE SKIP LOCKED` +
//! `UPDATE`, see `EmailOutboxRepository::claim_pending`) instead of holding a
//! transaction open during the slow SMTP call. The claim sets `next_attempt_at`
//! to "now + lease": if the process dies while sending, the entry becomes
//! claimable again after the lease, no extra "in progress" status needed. Several
//! instances can run the worker at the same time.
//!
//! # Failures
//! * temporary (network, 4xx from the server): retry with exponential backoff
//!   until `max_attempts`, then `failed`,
//! * permanent (5xx from the server, invalid address, broken template or queued
//!   data): `failed` at once, retrying cannot help,
//! * the team is gone: the row is dropped.
//!
//! # What is logged
//! Never the recipient address and never the server's answer (it often repeats
//! the address). Logs carry the outbox id, the mail type, the attempt number and
//! a short error class. The (truncated) error text is stored in
//! `email_outbox.last_error`, which the retention job deletes.

use std::time::Duration;

use chrono::Utc;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, MultiPart, SinglePart, header::ContentType},
};
use opentelemetry::KeyValue;
use tokio::sync::watch;
use tracing::{Instrument, debug, error, info, warn};

use super::{
    context::{ContextError, MailSettings, build_context},
    templates::{EmailTemplates, RenderedEmail},
};
use crate::{
    domain::mail::{EmailOutbox, EmailType},
    error::AppError,
    infrastructure::{Database, db::EmailOutboxRepository},
    telemetry::metrics::metrics,
};

#[derive(Debug, Clone)]
pub struct EmailWorkerConfig {
    pub poll_interval: Duration,
    pub batch_size: i64,
    pub lease_seconds: i64,
    pub max_attempts: i32,
}

/// Everything the worker needs. Cheap to clone.
#[derive(Clone)]
pub struct EmailWorker {
    pub db: Database,
    pub templates: std::sync::Arc<EmailTemplates>,
    pub transport: AsyncSmtpTransport<Tokio1Executor>,
    pub sender: Mailbox,
    pub settings: MailSettings,
    pub config: EmailWorkerConfig,
}

/// A failed attempt. `class` is safe to log, `detail` is only stored.
#[derive(Debug)]
struct SendFailure {
    class: &'static str,
    detail: String,
    permanent: bool,
}

fn type_name(t: EmailType) -> &'static str {
    match t {
        EmailType::Invitation => "invitation",
        EmailType::RouteUpdate => "route_update",
        EmailType::AdminNotification => "admin_notification",
        EmailType::PersonInvitation => "person_invitation",
    }
}

/// Starts the worker; stops when `shutdown` fires.
pub fn spawn(worker: EmailWorker, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        info!(
            poll_seconds = worker.config.poll_interval.as_secs(),
            batch = worker.config.batch_size,
            "Email worker started"
        );
        loop {
            match run_once(&worker).await {
                Ok(n) if n > 0 => debug!(processed = n, "Email worker processed entries"),
                Ok(_) => {}
                Err(e) => {
                    error!(event.name = "email.claim_failed", error = %e, "Email worker: claiming failed")
                }
            }
            if let Ok(pending) = EmailOutboxRepository.count_pending(&worker.db.pool).await {
                metrics().email_queue.record(pending.max(0) as u64, &[]);
            }
            tokio::select! {
                _ = tokio::time::sleep(worker.config.poll_interval) => {}
                _ = shutdown.changed() => break,
            }
        }
        info!("Email worker stopped");
    });
}

async fn run_once(worker: &EmailWorker) -> Result<usize, AppError> {
    let claimed = EmailOutboxRepository
        .claim_pending(
            &worker.db.pool,
            worker.config.batch_size,
            worker.config.lease_seconds,
        )
        .await?;
    let count = claimed.len();
    for row in claimed {
        let span = tracing::info_span!(
            "mail.send",
            otel.kind = "producer",
            email.type = type_name(row.email_type),
            outbox.id = %row.id,
            outbox.attempt = row.attempts,
        );
        process_one(worker, row).instrument(span).await;
    }
    Ok(count)
}

fn record(email_type: EmailType, outcome: &'static str) {
    metrics().emails.add(
        1,
        &[
            KeyValue::new("type", type_name(email_type)),
            KeyValue::new("outcome", outcome),
        ],
    );
}

async fn process_one(worker: &EmailWorker, row: EmailOutbox) {
    let repo = EmailOutboxRepository;
    let result = send_one(worker, &row).await;
    let now = Utc::now();

    match result {
        Ok(()) => {
            record(row.email_type, "sent");
            if let Err(e) = repo.complete_success(&worker.db.pool, &row.id, &now).await {
                error!(outbox.id = %row.id, error = %e, "Mail was sent but could not be marked as sent");
            }
        }
        Err(Skip::Gone) => {
            record(row.email_type, "dropped");
            debug!(outbox.id = %row.id, "Team is gone, mail dropped");
            if let Err(e) = repo.delete_by_id(&worker.db.pool, &row.id).await {
                error!(outbox.id = %row.id, error = %e, "Dropped mail could not be deleted");
            }
        }
        Err(Skip::Failure(failure)) => {
            // a permanent failure is recorded as "attempts exhausted"
            let attempts = if failure.permanent {
                worker.config.max_attempts
            } else {
                row.attempts
            };
            let final_failure = attempts >= worker.config.max_attempts;
            record(
                row.email_type,
                if final_failure { "failed" } else { "retry" },
            );
            warn!(
                event.name = "email.send_failed",
                outbox.id = %row.id,
                attempts = row.attempts,
                error.class = failure.class,
                final_failure,
                "Mail delivery failed"
            );
            let detail: String = failure.detail.chars().take(300).collect();
            if let Err(e) = repo
                .complete_failure(
                    &worker.db.pool,
                    &row.id,
                    &detail,
                    attempts,
                    worker.config.max_attempts,
                    backoff_seconds(row.attempts),
                )
                .await
            {
                error!(outbox.id = %row.id, error = %e, "Failure could not be recorded");
            }
        }
    }
}

/// Exponential backoff capped at 30 minutes: 30s, 60s, 120s, ...
fn backoff_seconds(attempts: i32) -> i64 {
    const BASE_SECONDS: i64 = 30;
    const MAX_SECONDS: i64 = 30 * 60;
    let exponent = attempts.saturating_sub(1).clamp(0, 10) as u32;
    (BASE_SECONDS.saturating_mul(1i64 << exponent)).min(MAX_SECONDS)
}

enum Skip {
    Gone,
    Failure(SendFailure),
}

async fn send_one(worker: &EmailWorker, row: &EmailOutbox) -> Result<(), Skip> {
    let context = match build_context(&worker.db, &worker.settings, row).await {
        Ok(c) => c,
        Err(ContextError::Gone) => return Err(Skip::Gone),
        Err(ContextError::Invalid(detail)) => {
            return Err(Skip::Failure(SendFailure {
                class: "invalid_context",
                detail,
                permanent: true,
            }));
        }
        Err(ContextError::Temporary(e)) => {
            return Err(Skip::Failure(SendFailure {
                class: "database",
                detail: e.to_string(),
                permanent: false,
            }));
        }
    };

    let rendered = worker
        .templates
        .render(row.email_type, &context)
        .map_err(|e| {
            Skip::Failure(SendFailure {
                class: "template",
                detail: format!("template rendering failed: {e}"),
                permanent: true,
            })
        })?;

    let message = build_message(&worker.sender, &row.recipient_email, rendered)?;

    worker.transport.send(message).await.map_err(|e| {
        Skip::Failure(SendFailure {
            class: if e.is_permanent() {
                "smtp_permanent"
            } else {
                "smtp_temporary"
            },
            detail: format!("SMTP: {e}"),
            permanent: e.is_permanent(),
        })
    })?;
    Ok(())
}

fn build_message(
    sender: &Mailbox,
    recipient: &str,
    rendered: RenderedEmail,
) -> Result<Message, Skip> {
    let to: Mailbox = recipient.parse().map_err(|_| {
        Skip::Failure(SendFailure {
            class: "invalid_recipient",
            detail: "invalid recipient address".to_string(),
            permanent: true,
        })
    })?;
    Message::builder()
        .from(sender.clone())
        .to(to)
        .subject(rendered.subject)
        .multipart(
            MultiPart::alternative()
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_PLAIN)
                        .body(rendered.text_body),
                )
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_HTML)
                        .body(rendered.html_body),
                ),
        )
        .map_err(|e| {
            Skip::Failure(SendFailure {
                class: "message",
                detail: format!("failed to build message: {e}"),
                permanent: true,
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered() -> RenderedEmail {
        RenderedEmail {
            subject: "Hi".into(),
            html_body: "<p>x</p>".into(),
            text_body: "x".into(),
        }
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        assert_eq!(backoff_seconds(1), 30);
        assert_eq!(backoff_seconds(2), 60);
        assert_eq!(backoff_seconds(3), 120);
        assert_eq!(backoff_seconds(50), 30 * 60);
        assert_eq!(backoff_seconds(0), 30);
    }

    #[test]
    fn an_invalid_recipient_is_a_permanent_failure() {
        let sender: Mailbox = "noreply@example.org".parse().unwrap();
        match build_message(&sender, "not an address", rendered()) {
            Err(Skip::Failure(f)) => {
                assert!(f.permanent);
                assert_eq!(f.class, "invalid_recipient");
                // the address must not end up in the stored text either
                assert!(!f.detail.contains("not an address"));
            }
            _ => panic!("expected a permanent failure"),
        }
    }

    #[test]
    fn a_valid_message_has_both_text_and_html() {
        let sender: Mailbox = "noreply@example.org".parse().unwrap();
        let message = build_message(&sender, "guest@example.org", rendered())
            .ok()
            .expect("message");
        let raw = String::from_utf8(message.formatted()).unwrap();
        assert!(raw.contains("text/plain"));
        assert!(raw.contains("text/html"));
        assert!(raw.contains("Subject: Hi"));
    }
}
