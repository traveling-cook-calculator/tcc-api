//! Retention policy: how long which personal data may be kept.
//!
//! Purpose limitation and storage limitation (Art. 5 (1) b, e GDPR): the data
//! of a Cook-and-Run is needed to organise the event. Once the event is over
//! the purpose is fulfilled and the data has to go. The periods are
//! configuration (`RETENTION_*`, see `config.rs`), the rules live here so that
//! they are the same for the background job, the tests and the documentation
//! (`docs/DATENSCHUTZ.md`).

/// All periods are in days unless the name says otherwise.
#[derive(Debug, Clone)]
pub struct RetentionPolicy {
    /// Master switch of the background job.
    pub enabled: bool,
    /// Only count and log what would be deleted. Recommended for the first
    /// rollout.
    pub dry_run: bool,
    /// Pause between two runs of the job (seconds).
    pub interval_secs: u64,
    /// Maximum number of projects that are processed per run and stage, so
    /// that a run never holds locks for a long time.
    pub batch_size: i64,
    /// Participant data (teams, notes, audit entries, mails, plan) is deleted
    /// this many days after the event (`project.occur`).
    pub participant_data_days: i64,
    /// Upper limit that does not depend on the event date: participant data is deleted at the
    /// latest this many days after a team registered, even if the organiser moved the event
    /// date far into the future (storage limitation, Art. 5 Abs. 1 lit. e GDPR).
    pub participant_max_age_days: i64,
    /// Contact data of a canceled team (mail, phone, diets, reason, queued
    /// mails) is wiped this many days after the cancellation.
    pub canceled_team_days: i64,
    /// The whole project (organiser data) is deleted this many days after the
    /// later of the event date and the last edit.
    pub project_days: i64,
    /// Delivered mails (they hold the recipient and the team token).
    pub outbox_sent_days: i64,
    /// Mails that finally failed.
    pub outbox_failed_days: i64,
    /// Mails that were never delivered (stuck in the queue).
    pub outbox_pending_days: i64,
    /// Audit entries without a team (safety net, normally they are redacted
    /// or deleted together with the team).
    pub orphan_audit_days: i64,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        RetentionPolicy {
            enabled: true,
            dry_run: false,
            interval_secs: 3600,
            batch_size: 50,
            participant_data_days: 30,
            // an event may be at most 12 months ahead (366 days) + 30 days + buffer
            participant_max_age_days: 450,
            canceled_team_days: 14,
            project_days: 365,
            outbox_sent_days: 14,
            outbox_failed_days: 30,
            outbox_pending_days: 7,
            orphan_audit_days: 30,
        }
    }
}

impl RetentionPolicy {
    /// Rejects settings that would silently destroy data too early or that
    /// contradict each other.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            (
                "RETENTION_PARTICIPANT_DATA_DAYS",
                self.participant_data_days,
            ),
            (
                "RETENTION_PARTICIPANT_MAX_AGE_DAYS",
                self.participant_max_age_days,
            ),
            ("RETENTION_CANCELED_TEAM_DAYS", self.canceled_team_days),
            ("RETENTION_PROJECT_DAYS", self.project_days),
            ("RETENTION_OUTBOX_SENT_DAYS", self.outbox_sent_days),
            ("RETENTION_OUTBOX_FAILED_DAYS", self.outbox_failed_days),
            ("RETENTION_OUTBOX_PENDING_DAYS", self.outbox_pending_days),
            ("RETENTION_ORPHAN_AUDIT_DAYS", self.orphan_audit_days),
        ];
        for (name, value) in positive {
            if !(1..=3650).contains(&value) {
                return Err(format!("{name} must be between 1 and 3650 days"));
            }
        }
        if self.project_days < self.participant_data_days {
            return Err(
                "RETENTION_PROJECT_DAYS must not be shorter than RETENTION_PARTICIPANT_DATA_DAYS"
                    .to_string(),
            );
        }
        if self.participant_max_age_days < self.participant_data_days {
            return Err(
                "RETENTION_PARTICIPANT_MAX_AGE_DAYS must not be shorter than RETENTION_PARTICIPANT_DATA_DAYS"
                    .to_string(),
            );
        }
        if self.interval_secs < 60 {
            return Err("RETENTION_INTERVAL_SECONDS must be at least 60".to_string());
        }
        if !(1..=1000).contains(&self.batch_size) {
            return Err("RETENTION_BATCH_SIZE must be between 1 and 1000".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_policy_is_valid() {
        RetentionPolicy::default().validate().unwrap();
    }

    #[test]
    fn contradicting_or_dangerous_settings_are_rejected() {
        let p = RetentionPolicy {
            participant_data_days: 0,
            ..RetentionPolicy::default()
        };
        assert!(p.validate().is_err());

        let p = RetentionPolicy {
            project_days: 10,
            ..RetentionPolicy::default()
        };
        assert!(p.validate().is_err());

        let p = RetentionPolicy {
            interval_secs: 5,
            ..RetentionPolicy::default()
        };
        assert!(p.validate().is_err());
    }
}
