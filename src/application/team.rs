use chrono::Utc;
use uuid::Uuid;

use crate::{
    api::auth::ACCESS_TOKEN_HEADER,
    domain::{
        audit_log::{
            AuditAction::{self},
            AuditActorType, CanceledEntry, CreatedEntry, EmailVerifiedEntry,
            ResendVerificationMailEntry, UpdateEntry,
        },
        mail::{AdminNotificationMail, AdminNotificationReason, EmailType, InvitationMail},
        team::{
            RequiredField, ShareTeamConfig, Team, TeamSortOption,
            TeamStatus::{self},
        },
    },
    error::AppError::{self, TeamNotFound},
    infrastructure::{
        Database,
        db::{
            ProjectRepository, address::AddressRepository, audit_log::AuditLogRepository,
            email_outbox::EmailOutboxRepository, plan::PlanRepository,
            retention::RetentionRepository, sharing::ShareRepository, team::TeamRepository,
        },
    },
};

/// Maximum number of teams a single project may contain (canceled teams
/// included). Keeping this at `u8::MAX` guarantees that the `u8` counters used
/// for pagination can never overflow.
pub const MAX_TEAMS_PER_PROJECT: u8 = u8::MAX;

/// Maximum number of audit log entries per team. Once a team has this many
/// entries it can no longer be modified (update, cancel, resend verification),
/// because every modification writes a new entry. Keeping this at `u8::MAX`
/// guarantees that the audit log pagination counters can never overflow.
pub const MAX_AUDIT_LOG_ENTRIES_PER_TEAM: u8 = u8::MAX;

/// Fails with `AuditLogLimitReached` (409) if the audit log of the team is full.
///
/// Must be called inside the transaction that holds the team row lock
/// (`select_locked_*`). That lock serializes all modifications of the team, so
/// the count cannot be raced by another writer.
pub(crate) async fn ensure_audit_log_capacity(
    conn: &mut sqlx::PgConnection,
    team_id: &Uuid,
) -> Result<(), AppError> {
    let entries = AuditLogRepository
        .count_by_team(&mut *conn, team_id)
        .await?;
    if entries >= i64::from(MAX_AUDIT_LOG_ENTRIES_PER_TEAM) {
        return Err(AppError::audit_log_limit_reached(
            *team_id,
            MAX_AUDIT_LOG_ENTRIES_PER_TEAM,
        ));
    }
    Ok(())
}

/// Fails with `TeamLimitReached` (400) if the project already holds
/// `MAX_TEAMS_PER_PROJECT` teams.
fn ensure_below_team_limit(team_count: u8, project_id: &Uuid) -> Result<(), AppError> {
    if team_count >= MAX_TEAMS_PER_PROJECT {
        return Err(AppError::team_limit_reached(
            MAX_TEAMS_PER_PROJECT,
            *project_id,
        ));
    }
    Ok(())
}

pub async fn get_list(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
    limit: u8,
    offset: u8,
    team_sort_option: Option<TeamSortOption>,
) -> Result<(u8, Vec<Team>), AppError> {
    let mut tx = db.pool.begin().await?;

    // Fail with 404 if the project does not exist or belongs to another user,
    // so that neither data nor a total count is exposed.
    ProjectRepository
        .select(&mut *tx, project_id, user_id)
        .await?;

    let total = TeamRepository
        .count_for_project(&mut *tx, project_id)
        .await?;

    let result = TeamRepository
        .select_page_meta_for_project(
            &mut *tx,
            project_id,
            user_id,
            limit,
            offset,
            team_sort_option,
        )
        .await?;

    Ok((total, result))
}

#[tracing::instrument(skip(db))]
pub async fn get(
    db: &Database,
    project_id: &Uuid,
    user_id: &str,
    team_id: &Uuid,
) -> Result<Team, AppError> {
    let mut tx = db.pool.begin().await?;
    TeamRepository
        .select(&mut *tx, team_id, project_id, user_id)
        .await
}

#[tracing::instrument(skip(db, access_token))]
pub async fn get_by_token(
    db: &Database,
    project_id: &Uuid,
    team_id: &Uuid,
    access_token: &str,
) -> Result<Team, AppError> {
    let mut tx = db.pool.begin().await?;
    TeamRepository
        .select_by_token(&mut *tx, project_id, team_id, access_token)
        .await
}

/// At most this many invitation mails per address and hour (see
/// `count_recent_invitations`). Set once at startup from the configuration
/// (`INVITATIONS_PER_ADDRESS_PER_HOUR`, lifted by `DISABLE_RATE_LIMIT`).
static MAX_INVITATIONS_PER_ADDRESS_PER_HOUR: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(5);

pub fn configure_invitation_limit(per_hour: i64) {
    MAX_INVITATIONS_PER_ADDRESS_PER_HOUR.store(per_hour, std::sync::atomic::Ordering::Relaxed);
}

/// A fresh secret for the confirmation link and its hash. The secret goes into the mail, only
/// the hash is stored.
pub(crate) fn new_verify_secret() -> (String, String) {
    let secret = Uuid::new_v4().to_string();
    let hash = hash_secret(&secret);
    (secret, hash)
}

fn hash_secret(secret: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(secret.as_bytes()))
}

fn secret_matches(stored_hash: &str, provided_secret: &str) -> bool {
    use subtle::ConstantTimeEq;
    stored_hash
        .as_bytes()
        .ct_eq(hash_secret(provided_secret).as_bytes())
        .into()
}

/// Abuse protection: the registration is public, so an address is not proven to belong to the
/// person who enters it. Only this many invitation mails go to one address per hour.
pub(crate) async fn ensure_invitation_allowed(
    conn: &mut sqlx::PgConnection,
    mail: &str,
    now: &chrono::DateTime<Utc>,
) -> Result<(), AppError> {
    let recent = EmailOutboxRepository
        .count_recent_invitations(&mut *conn, mail, &(*now - chrono::Duration::hours(1)))
        .await?;
    if recent >= MAX_INVITATIONS_PER_ADDRESS_PER_HOUR.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(AppError::too_many_requests(3600));
    }
    Ok(())
}

pub async fn create(db: &Database, user_id: Option<&str>, data: &Team) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    // Lock the project row before counting teams. This serializes concurrent
    // team creations for the same project, so the team limits cannot be
    // exceeded by a race. Fails with `ProjectNotFound` if the project does not
    // exist.
    ProjectRepository
        .lock_unsafe(&mut *tx, &data.project_id)
        .await?;

    let is_owner = match user_id {
        Some(uid) => match ProjectRepository
            .select(&mut *tx, &data.project_id, uid)
            .await
        {
            Ok(project) => project.user_id == uid,
            Err(AppError::ProjectNotFound(_)) => false,
            Err(e) => return Err(e),
        },
        None => false,
    };

    // `count_for_project` saturates at `u8::MAX`, so the limit checks below also
    // hold for legacy data that already exceeds the limit.
    let team_count = TeamRepository
        .count_for_project(&mut *tx, &data.project_id)
        .await?;

    // Participants (everyone except the project owner) must pass the share
    // configuration checks. Owners skip them.
    let mut verify_secret_hash: Option<String> = None;
    let participant_context = if is_owner {
        None
    } else {
        // Check the share configuration.
        let share_config = ShareRepository.select(&mut *tx, &data.project_id).await?;

        check_share_config(data, &share_config, true)?;
        ensure_fields_allowed(data, None, &share_config)?;

        // Canceled teams have given their place back.
        if let Some(max_teams) = share_config.max_teams {
            let active = TeamRepository
                .count_not_canceled_for_project(&mut *tx, &data.project_id)
                .await?;
            if active >= max_teams {
                return Err(AppError::team_limit_reached(max_teams, data.project_id));
            }
        }

        let project = ProjectRepository
            .select_unsafe(&mut *tx, &data.project_id)
            .await?;

        Some((share_config, project))
    };

    // Hard upper bound that applies to owners and participants alike.
    ensure_below_team_limit(team_count, &data.project_id)?;

    // A team with this id already exists (in any project): report a conflict.
    // Nothing has been written yet, so dropping the transaction is enough.
    match TeamRepository.select_by_id_unsafe(&mut *tx, &data.id).await {
        Ok(_) => return Err(AppError::team_already_exists(data.id)),
        Err(TeamNotFound(_, _, _)) => {}
        Err(e) => return Err(e),
    }

    let team = if let Some((share_config, project)) = participant_context {
        let mut team = data.clone();

        apply_diets_consent(&mut team, None, now, true)?;
        if share_config.require_adult {
            if data.adult_confirmed_at.is_none() {
                return Err(AppError::bad_request(
                    "the minimum age of the event has to be confirmed".to_string(),
                ));
            }
            team.adult_confirmed_at = Some(now);
        } else {
            team.adult_confirmed_at = None;
        }

        team.status = if share_config.default_needs_check {
            TeamStatus::Review
        } else {
            TeamStatus::Active
        };

        if let Some(admin_mail) = project.admin_notification_email {
            if share_config.notify_admin_on_create {
                let context = AdminNotificationMail {
                    project_name: project.name.clone(),
                    project_id: Some(project.id),
                    team_name: team.name.clone(),
                    reason: AdminNotificationReason::TeamRegestration,
                };

                EmailOutboxRepository
                    .insert(
                        &mut *tx,
                        &team.id,
                        &admin_mail,
                        EmailType::AdminNotification,
                        &context,
                        &now,
                    )
                    .await?;
            }
        } else if share_config.notify_admin_on_create {
            tracing::warn!(
                project.id = %project.id,
                "project has no admin notification email"
            );
        }

        if let Some(team_mail) = team.mail.clone() {
            ensure_invitation_allowed(&mut tx, &team_mail, &now).await?;
            let (secret, hash) = new_verify_secret();
            verify_secret_hash = Some(hash);
            EmailOutboxRepository
                .insert(
                    &mut *tx,
                    &team.id,
                    &team_mail,
                    EmailType::Invitation,
                    &InvitationMail {
                        team_name: team.name.clone(),
                        project_name: project.name.clone(),
                        project_id: Some(project.id),
                        access_token: team.access_token.clone(),
                        require_email_verification: share_config.require_email_verification,
                        verify_secret: Some(secret),
                    },
                    &now,
                )
                .await?;
        }

        team
    } else {
        // The organiser enters the team himself: no consent record is invented for the diets.
        let mut team = data.clone();
        apply_diets_consent(&mut team, None, now, false)?;
        team
    };

    AddressRepository.insert(&mut *tx, &team.address).await?;
    TeamRepository.insert(&mut *tx, &team).await?;
    if let Some(hash) = &verify_secret_hash {
        TeamRepository
            .set_verify_secret_hash(&mut *tx, &team.id, Some(hash))
            .await?;
    }

    let actor_type = if is_owner {
        AuditActorType::Admin
    } else {
        AuditActorType::Participant
    };
    AuditLogRepository
        .insert(
            &mut *tx,
            &data.id,
            actor_type,
            user_id.as_deref(),
            AuditAction::Created,
            &CreatedEntry {},
            &now,
        )
        .await?;

    PlanRepository
        .mark_stale_if_not_set_unsafe(&mut *tx, &data.project_id, &now)
        .await?;

    tx.commit().await?;
    Ok(())
}

fn check_share_config(
    team: &Team,
    share_config: &ShareTeamConfig,
    is_creation: bool,
) -> Result<(), AppError> {
    let deadline_opt = if is_creation {
        share_config.registration_deadline
    } else {
        // An unconfirmed address does not lock the team: a wrong address has to be correctable
        // (and the team cancelable). `require_email_verification` is a matter of the organiser's
        // admission, the team is told so on its page.
        share_config.edit_deadline
    };

    if let Some(deadline) = deadline_opt
        && deadline < Utc::now()
    {
        return Err(AppError::deadline_exceeded(deadline, team.project_id));
    }

    for required_field in &share_config.required_fields {
        if !team.has_field(required_field) {
            return Err(AppError::missing_required_field(
                *required_field,
                team.project_id,
            ));
        }
    }

    Ok(())
}

/// A guest may only enter what the organiser allowed. `existing` is what the team already
/// holds (nothing for a new team): a detail that is not allowed may stay as it is, but not
/// be set or changed.
fn ensure_fields_allowed(
    candidate: &Team,
    existing: Option<&Team>,
    share_config: &ShareTeamConfig,
) -> Result<(), AppError> {
    let unchanged = |field: RequiredField| -> bool {
        match field {
            RequiredField::Mail => candidate.mail == existing.and_then(|team| team.mail.clone()),
            RequiredField::Phone => candidate.phone == existing.and_then(|team| team.phone.clone()),
            RequiredField::Members => candidate.members == existing.and_then(|team| team.members),
            RequiredField::Diets => candidate.diets == existing.and_then(|team| team.diets.clone()),
        }
    };
    for field in [
        RequiredField::Mail,
        RequiredField::Phone,
        RequiredField::Members,
        RequiredField::Diets,
    ] {
        if !share_config.allows(field) && !unchanged(field) {
            return Err(AppError::bad_request(format!(
                "'{field}' may not be entered for this project"
            )));
        }
    }
    Ok(())
}

fn has_diets(team: &Team) -> bool {
    team.diets.as_deref().is_some_and(|d| !d.trim().is_empty())
}

/// Keeps the consent record of the dietary information consistent with the diets themselves
/// (Art. 7 Abs. 1 and Abs. 3 GDPR, Art. 9 Abs. 2 lit. a GDPR):
///  * no diets: no consent record either (withdrawal leaves nothing behind),
///  * diets unchanged: the stored record stays,
///  * new or changed diets: the client must have sent the version of the consent text the
///    guest agreed to (`team.diets_consent_version`); the time is set by the server. With
///    `strict == false` (the organiser enters diets himself) no record is required, but none
///    is invented either.
fn apply_diets_consent(
    team: &mut Team,
    existing: Option<&Team>,
    now: chrono::DateTime<Utc>,
    strict: bool,
) -> Result<(), AppError> {
    if !has_diets(team) {
        team.diets = None;
        team.diets_consent_at = None;
        team.diets_consent_version = None;
        return Ok(());
    }
    if let Some(existing) = existing
        && existing.diets == team.diets
    {
        team.diets_consent_at = existing.diets_consent_at;
        team.diets_consent_version = existing.diets_consent_version.clone();
        return Ok(());
    }
    match team.diets_consent_version.as_deref() {
        Some(version) if !version.trim().is_empty() && version.len() <= 40 => {
            team.diets_consent_at = Some(now);
        }
        _ if strict => {
            return Err(AppError::bad_request(
                "dietary information needs the consent to its processing".to_string(),
            ));
        }
        _ => {
            team.diets_consent_at = None;
            team.diets_consent_version = None;
        }
    }
    Ok(())
}

/// Admin update of a team's master data.
///
/// `new_status` is the status submitted by the admin. If it is `None`, the
/// existing status is kept unchanged (a status is never reset implicitly).
pub async fn update(db: &mut Database, user_id: &str, data: &Team) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    let existing = TeamRepository
        .select_locked_for_admin_update(&mut *tx, &data.id, &data.project_id, user_id)
        .await?
        .ok_or_else(|| AppError::team_not_found(data.id, user_id.to_string(), data.project_id))?;

    if existing.status == TeamStatus::Canceled {
        return Err(AppError::team_canceled());
    }

    ensure_audit_log_capacity(&mut *tx, &existing.id).await?;

    let mut team = existing.clone();
    team.name = data.name.clone();
    team.edited = now.clone();
    team.mail = data.mail.clone();
    team.phone = data.phone.clone();
    team.members = data.members.clone();
    team.diets = data.diets.clone();
    team.contact_name = data.contact_name.clone();
    team.diets_consent_version = None;
    apply_diets_consent(&mut team, Some(&existing), now, false)?;
    team.status = data.status.clone();

    if data.address != existing.address {
        team.address.address = data.address.address.clone();
        team.address.latitude = data.address.latitude.clone();
        team.address.longitude = data.address.longitude.clone();
        AddressRepository.update(&mut *tx, &team.address).await?;
        PlanRepository
            .mark_stale_if_not_set_unsafe(&mut *tx, &data.project_id, &now)
            .await?;
    }

    TeamRepository.update_fields(&mut *tx, &team).await?;
    if data.mail != existing.mail {
        // A different address has not been confirmed. The organiser can send the invitation
        // (with a new confirmation link) from the team's page.
        TeamRepository
            .reset_email_verification(&mut *tx, &team.id)
            .await?;
    }

    let changed_fields = team.get_changed_fields(&existing);

    AuditLogRepository
        .insert(
            &mut *tx,
            &data.id,
            AuditActorType::Admin,
            Some(user_id),
            AuditAction::Updated,
            &UpdateEntry { changed_fields },
            &now,
        )
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn update_by_token(
    db: &mut Database,
    access_token: &str,
    data: &Team,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    let existing = TeamRepository
        .select_locked_by_token(&mut *tx, &data.id, &data.project_id, access_token)
        .await?
        .ok_or(AppError::team_not_found_by_token())?;

    if existing.status == TeamStatus::Canceled {
        return Err(AppError::team_canceled());
    }

    // Every update writes an audit log entry, so a full audit log blocks it.
    ensure_audit_log_capacity(&mut *tx, &existing.id).await?;

    let share_config = ShareRepository.select(&mut *tx, &data.project_id).await?;

    // Withdrawing the consent (deleting the dietary information) must be possible at any time,
    // so after the edit deadline an update that does nothing else still goes through.
    let withdraws_diets_only = has_diets(&existing)
        && !has_diets(data)
        && data.name == existing.name
        && data.mail == existing.mail
        && data.phone == existing.phone
        && data.members == existing.members
        && data.address == existing.address;
    if !withdraws_diets_only {
        check_share_config(data, &share_config, false)?;
    }
    ensure_fields_allowed(data, Some(&existing), &share_config)?;

    let mut team = existing.clone();
    team.name = data.name.clone();
    team.edited = now.clone();
    team.mail = data.mail.clone();
    team.phone = data.phone.clone();
    team.members = data.members.clone();
    team.diets = data.diets.clone();
    team.contact_name = data.contact_name.clone();
    team.diets_consent_version = data.diets_consent_version.clone();
    apply_diets_consent(&mut team, Some(&existing), now, true)?;

    // Only details the organiser lets the guest enter can put the team into review.
    let needs_review = share_config
        .review_trigger_fields
        .iter()
        .filter(|field| share_config.allows(**field))
        .any(|field| match field {
            RequiredField::Mail => data.mail != existing.mail,
            RequiredField::Phone => data.phone != existing.phone,
            RequiredField::Members => data.members != existing.members,
            // Deleting the dietary information is a withdrawal, nothing the organiser must review.
            RequiredField::Diets => has_diets(data) && data.diets != existing.diets,
        });

    if needs_review {
        team.status = TeamStatus::Review;
    }

    if data.address != existing.address {
        team.address.address = data.address.address.clone();
        team.address.latitude = data.address.latitude.clone();
        team.address.longitude = data.address.longitude.clone();
        AddressRepository.update(&mut *tx, &team.address).await?;
        PlanRepository
            .mark_stale_if_not_set_unsafe(&mut *tx, &data.project_id, &now)
            .await?;
    }

    TeamRepository.update_fields(&mut *tx, &team).await?;

    let project = ProjectRepository
        .select_unsafe(&mut *tx, &data.project_id)
        .await?;

    if data.mail != existing.mail {
        // The new address is not confirmed. A mail with a new confirmation link goes there; the
        // old link stops working.
        TeamRepository
            .reset_email_verification(&mut *tx, &team.id)
            .await?;
        if let Some(new_mail) = &team.mail {
            ensure_invitation_allowed(&mut tx, new_mail, &now).await?;
            let (secret, hash) = new_verify_secret();
            TeamRepository
                .set_verify_secret_hash(&mut *tx, &team.id, Some(&hash))
                .await?;
            EmailOutboxRepository
                .insert(
                    &mut *tx,
                    &team.id,
                    new_mail,
                    EmailType::Invitation,
                    &InvitationMail {
                        team_name: team.name.clone(),
                        project_name: project.name.clone(),
                        project_id: Some(project.id),
                        access_token: team.access_token.clone(),
                        require_email_verification: share_config.require_email_verification,
                        verify_secret: Some(secret),
                    },
                    &now,
                )
                .await?;
        }
    }

    let changed_fields = team.get_changed_fields(&existing);

    AuditLogRepository
        .insert(
            &mut *tx,
            &data.id,
            AuditActorType::Participant,
            None,
            AuditAction::Updated,
            &UpdateEntry { changed_fields },
            &now,
        )
        .await?;

    if !needs_review || !share_config.notify_admin_on_review {
        tx.commit().await?;
        return Ok(());
    }

    if let Some(admin_mail) = project.admin_notification_email {
        let context = AdminNotificationMail {
            project_name: project.name.clone(),
            project_id: Some(project.id),
            team_name: team.name.clone(),
            reason: AdminNotificationReason::TeamUpdate,
        };

        EmailOutboxRepository
            .insert(
                &mut *tx,
                &team.id,
                &admin_mail,
                EmailType::AdminNotification,
                &context,
                &now,
            )
            .await?;
    } else {
        tracing::warn!(
            project.id = %project.id,
            "project has no admin notification email"
        );
    }
    tx.commit().await?;
    Ok(())
}

pub async fn delete(
    db: &mut Database,
    project_id: &Uuid,
    user_id: &str,
    team_id: &Uuid,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    let address_id = TeamRepository
        .delete(&mut *tx, team_id, project_id, user_id)
        .await?;
    // The team's address is referenced by nothing else; its queued/sent mails
    // hold the recipient address and the team token.
    AddressRepository.delete(&mut *tx, &address_id).await?;
    EmailOutboxRepository
        .delete_for_team(&mut *tx, team_id)
        .await?;
    // The audit entries outlive the team (who changed what, when), but they
    // hold the old and new values of personal data: those are removed now.
    RetentionRepository
        .redact_audit_of_teams(&mut *tx, &[*team_id])
        .await?;

    PlanRepository
        .mark_stale_if_not_set_unsafe(&mut *tx, project_id, &now)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn cancel_by_token(
    db: &mut Database,
    access_token: &str,
    project_id: &Uuid,
    team_id: &Uuid,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    let existing = TeamRepository
        .select_locked_by_token(&mut *tx, team_id, project_id, access_token)
        .await?
        .ok_or(AppError::team_not_found_by_token())?;

    if existing.status == TeamStatus::Canceled {
        return Ok(());
    }

    ensure_audit_log_capacity(&mut *tx, &existing.id).await?;

    let share_config = ShareRepository
        .select(&mut *tx, &existing.project_id)
        .await?;

    // Canceling and deleting one's data are the same action and are possible at any time, also
    // after the edit deadline (Art. 7 Abs. 3 and Art. 17 GDPR must not depend on a deadline).
    // Everything personal is deleted at once; the organiser keeps the team name, his own notes
    // and the information that the team canceled.
    TeamRepository
        .update_cancel(&mut *tx, &existing.id, &now)
        .await?;
    AddressRepository
        .update(
            &mut *tx,
            &crate::domain::address::Address {
                id: existing.address.id,
                ..crate::domain::address::Address::default()
            },
        )
        .await?;
    // Mails that are still queued for this team hold its address and its token.
    EmailOutboxRepository
        .delete_for_team(&mut *tx, &existing.id)
        .await?;
    // Earlier audit entries hold old and new values of personal data: they are anonymised.
    RetentionRepository
        .redact_audit_of_teams(&mut *tx, &[existing.id])
        .await?;

    AuditLogRepository
        .insert(
            &mut *tx,
            &existing.id,
            AuditActorType::Participant,
            None,
            AuditAction::Canceled,
            &CanceledEntry {},
            &now,
        )
        .await?;

    PlanRepository
        .mark_stale_if_not_set_unsafe(&mut *tx, project_id, &now)
        .await?;

    let project = ProjectRepository
        .select_unsafe(&mut *tx, &existing.project_id)
        .await?;

    if !share_config.notify_admin_on_cancel {
        tx.commit().await?;
        return Ok(());
    }

    if let Some(admin_mail) = project.admin_notification_email {
        let context = AdminNotificationMail {
            project_name: project.name.clone(),
            project_id: Some(project.id),
            team_name: existing.name.clone(),
            reason: AdminNotificationReason::TeamCanceled,
        };

        EmailOutboxRepository
            .insert(
                &mut *tx,
                &existing.id,
                &admin_mail,
                EmailType::AdminNotification,
                &context,
                &now,
            )
            .await?;
    } else {
        tracing::warn!(
            project.id = %project.id,
            "project has no admin notification email"
        );
    }
    tx.commit().await?;
    Ok(())
}

/// Confirms the mail address of a team. Needs BOTH the team's access token and the secret that
/// only the mail link carries: the token alone (the link the guest keeps) does not prove that
/// the guest can read the mailbox.
pub async fn verify_email(
    db: &mut Database,
    project_id: &Uuid,
    team_id: &Uuid,
    access_token: &str,
    secret: &str,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    let team = TeamRepository
        .select_locked_by_token(&mut *tx, team_id, project_id, access_token)
        .await?
        .ok_or(AppError::team_not_found_by_token())?;

    if team.status == TeamStatus::Canceled {
        return Err(AppError::team_canceled());
    }
    // Nothing to do (and nothing to learn from the secret) once it is confirmed.
    if team.email_verified_at.is_some() {
        return Ok(());
    }

    let stored = TeamRepository
        .select_verify_secret_hash(&mut *tx, team_id)
        .await?;
    let valid = match &stored {
        Some(hash) => secret_matches(hash, secret),
        None => {
            // Same work as a real comparison.
            let _ = secret_matches(&hash_secret("none"), secret);
            false
        }
    };
    if !valid {
        return Err(AppError::forbidden(
            "the confirmation link is invalid or has been replaced by a newer mail",
        ));
    }

    ensure_audit_log_capacity(&mut *tx, team_id).await?;
    TeamRepository
        .mark_email_verified(&mut *tx, team_id, &now)
        .await?;
    AuditLogRepository
        .insert(
            &mut *tx,
            team_id,
            AuditActorType::Participant,
            None,
            AuditAction::EmailVerified,
            &EmailVerifiedEntry {},
            &now,
        )
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Sends the invitation mail of a team again.
///
/// * Organiser: always possible (also after the mail was confirmed), not limited in number.
/// * Guest (access token): only while the address is unconfirmed, at most 3 times, and within
///   the per-address hourly limit.
///
/// While the address is unconfirmed every mail carries a NEW confirmation secret (the previous
/// link stops working); once it is confirmed the mail only holds the team link.
pub async fn request_verification_resend(
    db: &mut Database,
    project_id: &Uuid,
    team_id: &Uuid,
    access_token_opt: Option<&str>,
    user_id_opt: Option<&str>,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    let (is_admin, team) = if let Some(user_id) = user_id_opt {
        (
            true,
            TeamRepository
                .select_locked_for_admin_update(&mut *tx, team_id, project_id, user_id)
                .await?
                .ok_or_else(|| {
                    AppError::team_not_found(
                        team_id.clone(),
                        user_id.to_string(),
                        project_id.clone(),
                    )
                })?,
        )
    } else if let Some(access_token) = access_token_opt {
        (
            false,
            TeamRepository
                .select_locked_by_token(&mut *tx, team_id, project_id, access_token)
                .await?
                .ok_or_else(|| {
                    AppError::team_not_found(
                        team_id.clone(),
                        "NONE".to_string(),
                        project_id.clone(),
                    )
                })?,
        )
    } else {
        return Err(AppError::missing_header(ACCESS_TOKEN_HEADER.to_string()));
    };

    if team.status == TeamStatus::Canceled {
        return Err(AppError::team_canceled());
    }

    let already_verified = team.email_verified_at.is_some();

    if !is_admin {
        if already_verified {
            return Err(AppError::bad_request(
                "the mail address has already been confirmed",
            ));
        }
        if team.verification_resend_count >= crate::domain::team::MAX_GUEST_VERIFICATION_RESENDS {
            return Err(AppError::verification_resend_limit_reached(team.id));
        }
    }

    ensure_audit_log_capacity(&mut *tx, &team.id).await?;

    let team_mail = if let Some(mail) = team.mail {
        mail
    } else {
        return Err(AppError::missing_field("mail".to_string(), team.id));
    };

    if !is_admin {
        ensure_invitation_allowed(&mut tx, &team_mail, &now).await?;
        TeamRepository
            .increment_resend_count_by_token(&mut *tx, team_id)
            .await?;
    }

    let verify_secret = if already_verified {
        None
    } else {
        let (secret, hash) = new_verify_secret();
        TeamRepository
            .set_verify_secret_hash(&mut *tx, &team.id, Some(&hash))
            .await?;
        Some(secret)
    };

    let actor = if is_admin {
        AuditActorType::Admin
    } else {
        AuditActorType::Participant
    };

    AuditLogRepository
        .insert(
            &mut *tx,
            team_id,
            actor,
            user_id_opt,
            AuditAction::ResendVerificationMail,
            &ResendVerificationMailEntry {},
            &now,
        )
        .await?;

    let share_config = ShareRepository.select(&mut *tx, project_id).await?;
    let project = ProjectRepository
        .select_unsafe(&mut *tx, project_id)
        .await?;

    EmailOutboxRepository
        .insert(
            &mut *tx,
            &team.id,
            &team_mail,
            EmailType::Invitation,
            &InvitationMail {
                team_name: team.name.clone(),
                project_name: project.name.clone(),
                project_id: Some(project.id),
                access_token: team.access_token.clone(),
                require_email_verification: share_config.require_email_verification,
                verify_secret,
            },
            &now,
        )
        .await?;

    tx.commit().await?;
    Ok(())
}
