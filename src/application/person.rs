//! The persons of a team and who may do what with their data.
//!
//! The rules (Art. 6, 7, 9 GDPR):
//!
//! * The **organiser** (JWT of the project owner) controls the event data: he sees and edits all
//!   persons, but the main contact is edited with the team.
//! * The **main contact** (holder of the team key) registered the team. He may add members and
//!   keep their *contact data* (name, mail, phone) in order. He can neither enter nor see their
//!   dietary information: that is health data, and a consent to it can only be given by the person
//!   itself.
//! * A **member** (holder of the own key) sees and changes everything about themself, including
//!   the dietary information with the own consent, and deletes themself at any time.
//!
//! After the edit deadline only withdrawals remain (deleting the dietary information, deleting
//! oneself): Art. 7 Abs. 3 and Art. 17 GDPR do not depend on a deadline.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    application::team::{ensure_audit_log_capacity, ensure_invitation_allowed, new_verify_secret},
    domain::{
        audit_log::{AuditAction, AuditActorType, UpdateEntry},
        mail::{EmailType, InvitationMail, PersonInvitationMail},
        person::Person,
        team::{Team, TeamStatus},
    },
    error::AppError,
    infrastructure::{
        Database,
        db::{
            EmailOutboxRepository,
            audit_log::AuditLogRepository,
            person::PersonRepository,
            project::ProjectRepository,
            sharing::ShareRepository,
            team::{TeamRepository, token_matches},
        },
    },
};

/// A team has at most this many persons (main contact included).
pub const MAX_PERSONS_PER_TEAM: i64 = 20;

/// Who asks.
#[derive(Debug, Clone)]
pub enum Actor {
    /// The organiser: JWT of the project owner.
    Owner(String),
    /// The holder of the team key: the main contact.
    Team(String),
    /// The holder of a person's own key: only that person.
    Person(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Owner,
    MainContact,
    Own,
}

/// A person as the actor may see it: what he may not see is already taken out.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonView {
    pub person: Person,
    /// The person has dietary information (also when the actor does not see it).
    pub has_diets: bool,
    /// The person consented to the processing of the dietary information.
    pub consented: bool,
}

pub struct NewPerson {
    pub name: String,
    pub mail: Option<String>,
    pub phone: Option<String>,
}

pub struct PersonChange {
    pub name: String,
    pub mail: Option<String>,
    pub phone: Option<String>,
    pub diets: Option<String>,
    /// Version of the consent text the person agreed to (needed for new or changed diets).
    pub diets_consent_version: Option<String>,
}

fn clean(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn view(person: &Person, access: Access) -> PersonView {
    let mut shown = person.clone();
    let has_diets = person.diets.is_some();
    let consented = person.diets_consent_at.is_some();
    let sees_diets = match access {
        Access::Owner | Access::Own => true,
        // the main contact sees his own record, but not the health data of a member
        Access::MainContact => person.is_primary,
    };
    if !sees_diets {
        shown.diets = None;
        shown.diets_consent_at = None;
        shown.diets_consent_version = None;
    }
    // A member's key is shown to the organiser and to the main contact, who passes the link on
    // (or the mail does it); the member knows it already.
    if access == Access::Own || person.is_primary {
        shown.access_token = None;
    }
    PersonView {
        person: shown,
        has_diets,
        consented,
    }
}

async fn team_for(
    conn: &mut sqlx::PgConnection,
    actor: Actor,
    project_id: &Uuid,
    team_id: &Uuid,
) -> Result<(Team, Access), AppError> {
    match actor {
        Actor::Owner(user_id) => {
            let team = TeamRepository
                .select(&mut *conn, team_id, project_id, &user_id)
                .await?;
            Ok((team, Access::Owner))
        }
        Actor::Team(token) => {
            let team = TeamRepository
                .select_by_token(&mut *conn, project_id, team_id, &token)
                .await?;
            if team.status == TeamStatus::Canceled {
                return Err(AppError::team_canceled_no_data());
            }
            Ok((team, Access::MainContact))
        }
        Actor::Person(_) => Err(AppError::forbidden(
            "a person's own key only opens that person's record".to_string(),
        )),
    }
}

async fn person_for(
    conn: &mut sqlx::PgConnection,
    actor: Actor,
    project_id: &Uuid,
    team_id: &Uuid,
    person_id: &Uuid,
) -> Result<(Person, Access), AppError> {
    match actor {
        Actor::Person(token) => {
            let person = PersonRepository
                .select_in_project(&mut *conn, project_id, team_id, person_id)
                .await?
                .ok_or_else(AppError::person_not_found)?;
            // The key is compared in constant time; a wrong key and a missing person answer alike.
            match &person.access_token {
                Some(stored) if token_matches(stored, &token) => Ok((person, Access::Own)),
                _ => Err(AppError::person_not_found()),
            }
        }
        other => {
            let (_, access) = team_for(&mut *conn, other, project_id, team_id).await?;
            let person = PersonRepository
                .select(&mut *conn, team_id, person_id)
                .await?
                .ok_or_else(AppError::person_not_found)?;
            Ok((person, access))
        }
    }
}

/// `true` as long as guests may still change their details.
async fn edit_open(
    conn: &mut sqlx::PgConnection,
    project_id: &Uuid,
    now: DateTime<Utc>,
) -> Result<bool, AppError> {
    let share = ShareRepository.select(&mut *conn, project_id).await?;
    Ok(!share.edit_deadline.is_some_and(|deadline| deadline < now))
}

/// Keeps the consent record consistent with the dietary information of a member:
/// no diets, no record; unchanged diets keep their record; new or changed diets need the version
/// of the text the person agreed to (`strict`); the organiser enters diets without a record.
fn apply_consent(
    person: &mut Person,
    existing: &Person,
    version: Option<String>,
    now: DateTime<Utc>,
    strict: bool,
) -> Result<(), AppError> {
    if person.diets.is_none() {
        person.diets_consent_at = None;
        person.diets_consent_version = None;
        return Ok(());
    }
    if existing.diets == person.diets {
        person.diets_consent_at = existing.diets_consent_at;
        person.diets_consent_version = existing.diets_consent_version.clone();
        return Ok(());
    }
    match version.as_deref().map(str::trim) {
        Some(v) if !v.is_empty() && v.len() <= 40 => {
            person.diets_consent_at = Some(now);
            person.diets_consent_version = Some(v.to_string());
        }
        _ if strict => {
            return Err(AppError::bad_request(
                "dietary information needs the consent of the person to its processing".to_string(),
            ));
        }
        _ => {
            person.diets_consent_at = None;
            person.diets_consent_version = None;
        }
    }
    Ok(())
}

async fn queue_invitation(
    conn: &mut sqlx::PgConnection,
    person: &Person,
    team: &Team,
    project_id: &Uuid,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let (Some(mail), Some(token)) = (person.mail.as_deref(), person.access_token.as_deref()) else {
        return Ok(());
    };
    ensure_invitation_allowed(&mut *conn, mail, &now).await?;
    let project = ProjectRepository
        .select_unsafe(&mut *conn, project_id)
        .await?;
    EmailOutboxRepository
        .insert(
            &mut *conn,
            &team.id,
            mail,
            EmailType::PersonInvitation,
            &PersonInvitationMail {
                person_name: person.name.clone(),
                team_name: team.name.clone(),
                project_name: project.name.clone(),
                project_id: *project_id,
                person_id: person.id,
                access_token: token.to_string(),
            },
            &now,
        )
        .await
}

/// Adds a member to the team. The organiser or the main contact does it; the member gets an own
/// key (and, with an email address, the mail with the link) and completes the details itself.
pub async fn create_member(
    db: &Database,
    actor: Actor,
    project_id: &Uuid,
    team_id: &Uuid,
    new: NewPerson,
) -> Result<PersonView, AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    let (team, access) = team_for(&mut tx, actor, project_id, team_id).await?;
    if access != Access::Owner && !edit_open(&mut tx, project_id, now).await? {
        return Err(AppError::bad_request(
            "the edit deadline has passed".to_string(),
        ));
    }
    // Serialises concurrent additions, so the limit holds.
    sqlx::query("SELECT 1 FROM team WHERE id = $1 FOR UPDATE")
        .bind(team_id)
        .execute(&mut *tx)
        .await?;
    if PersonRepository.count_for_team(&mut *tx, team_id).await? >= MAX_PERSONS_PER_TEAM {
        return Err(AppError::bad_request(format!(
            "a team can have at most {MAX_PERSONS_PER_TEAM} people"
        )));
    }

    let name = new.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::bad_request(
            "the name must not be empty".to_string(),
        ));
    }
    let person = Person {
        id: Uuid::new_v4(),
        team_id: *team_id,
        is_primary: false,
        name,
        mail: clean(new.mail),
        phone: clean(new.phone),
        diets: None,
        diets_consent_at: None,
        diets_consent_version: None,
        access_token: Some(Uuid::new_v4().to_string()),
        created: now,
        edited: now,
    };
    PersonRepository.insert(&mut *tx, &person).await?;
    queue_invitation(&mut tx, &person, &team, project_id, now).await?;
    tx.commit().await?;
    Ok(view(&person, access))
}

/// All persons of a team as the actor may see them. A member can not list the team.
pub async fn list(
    db: &Database,
    actor: Actor,
    project_id: &Uuid,
    team_id: &Uuid,
) -> Result<Vec<PersonView>, AppError> {
    let mut conn = db.pool.acquire().await?;
    let (_, access) = team_for(&mut conn, actor, project_id, team_id).await?;
    let persons = PersonRepository
        .select_for_team(&mut *conn, team_id)
        .await?;
    Ok(persons.iter().map(|person| view(person, access)).collect())
}

pub async fn get(
    db: &Database,
    actor: Actor,
    project_id: &Uuid,
    team_id: &Uuid,
    person_id: &Uuid,
) -> Result<PersonView, AppError> {
    let mut conn = db.pool.acquire().await?;
    let (person, access) = person_for(&mut conn, actor, project_id, team_id, person_id).await?;
    Ok(view(&person, access))
}

/// Overwrites name, contact data and (where the actor may) the dietary information of a member.
pub async fn update(
    db: &Database,
    actor: Actor,
    project_id: &Uuid,
    team_id: &Uuid,
    person_id: &Uuid,
    change: PersonChange,
) -> Result<PersonView, AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();
    let (existing, access) = person_for(&mut tx, actor, project_id, team_id, person_id).await?;

    if existing.is_primary {
        return Err(AppError::bad_request(
            "the main contact is part of the team: change it with the team".to_string(),
        ));
    }
    let name = change.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::bad_request(
            "the name must not be empty".to_string(),
        ));
    }

    let mut updated = existing.clone();
    updated.name = name;
    updated.mail = clean(change.mail);
    updated.phone = clean(change.phone);
    updated.edited = now;

    let wants_diets = clean(change.diets);
    match access {
        Access::Owner => {
            updated.diets = wants_diets;
            apply_consent(
                &mut updated,
                &existing,
                change.diets_consent_version,
                now,
                false,
            )?;
        }
        Access::Own => {
            updated.diets = wants_diets;
            apply_consent(
                &mut updated,
                &existing,
                change.diets_consent_version,
                now,
                true,
            )?;
        }
        Access::MainContact => {
            // Only the person can enter or change its health data (and consent to it).
            if wants_diets.is_some() && wants_diets != existing.diets {
                return Err(AppError::forbidden(
                    "only the person itself can enter or change its dietary information"
                        .to_string(),
                ));
            }
        }
    }

    if access != Access::Owner && !edit_open(&mut tx, project_id, now).await? {
        // After the deadline only the withdrawal of the consent goes through.
        let withdraws_only = updated.name == existing.name
            && updated.mail == existing.mail
            && updated.phone == existing.phone
            && existing.diets.is_some()
            && updated.diets.is_none();
        if !withdraws_only {
            return Err(AppError::bad_request(
                "the edit deadline has passed".to_string(),
            ));
        }
    }

    PersonRepository.update(&mut *tx, &updated).await?;

    // The main contact (or the organiser) set a new address for the member: the member gets the
    // link there.
    if access != Access::Own && updated.mail.is_some() && updated.mail != existing.mail {
        let team = TeamRepository
            .select_by_id_unsafe(&mut *tx, team_id)
            .await?;
        queue_invitation(&mut tx, &updated, &team, project_id, now).await?;
    }
    tx.commit().await?;
    Ok(view(&updated, access))
}

/// Deletes a member and everything about them. Possible at any time. The main contact is part of
/// the team: it goes when the team cancels.
pub async fn delete(
    db: &Database,
    actor: Actor,
    project_id: &Uuid,
    team_id: &Uuid,
    person_id: &Uuid,
) -> Result<(), AppError> {
    let mut tx = db.pool.begin().await?;
    let (existing, _) = person_for(&mut tx, actor, project_id, team_id, person_id).await?;
    if existing.is_primary {
        return Err(AppError::bad_request(
            "the main contact can not be deleted on its own: cancel the team instead".to_string(),
        ));
    }
    PersonRepository
        .delete_member(&mut *tx, team_id, person_id)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Makes a member the main contact of the team. Everyone who holds the team key (and the
/// organiser) may do it: the team key is the one link of the team.
///
/// The main contact is part of the team, so the team data (mail, phone, dietary information and
/// contact name) now is the data of the new main contact. The former main contact becomes a
/// member with an own key (and, with a mail address, gets the link there). Dietary information
/// and its consent stay with the person they belong to. A different mail address of the main
/// contact is not confirmed yet: it gets the same confirmation mail as after a change of the
/// address in the team data.
pub async fn make_primary(
    db: &Database,
    actor: Actor,
    project_id: &Uuid,
    team_id: &Uuid,
    person_id: &Uuid,
) -> Result<PersonView, AppError> {
    let mut tx = db.pool.begin().await?;
    let now = Utc::now();

    let audit_user = match &actor {
        Actor::Owner(user_id) => Some(user_id.clone()),
        _ => None,
    };
    let (before, access) = team_for(&mut tx, actor, project_id, team_id).await?;
    if access != Access::Owner && !edit_open(&mut tx, project_id, now).await? {
        return Err(AppError::bad_request(
            "the edit deadline has passed".to_string(),
        ));
    }
    // Serialises this with every other change of the team.
    sqlx::query("SELECT 1 FROM team WHERE id = $1 FOR UPDATE")
        .bind(team_id)
        .execute(&mut *tx)
        .await?;

    let persons = PersonRepository.select_for_team(&mut *tx, team_id).await?;
    let new_primary = persons
        .iter()
        .find(|p| p.id == *person_id)
        .cloned()
        .ok_or_else(AppError::person_not_found)?;
    if new_primary.is_primary {
        return Ok(view(&new_primary, access));
    }
    let old_primary = persons
        .iter()
        .find(|p| p.is_primary)
        .cloned()
        .ok_or_else(AppError::person_not_found)?;
    ensure_audit_log_capacity(&mut tx, team_id).await?;

    let demoted_token = Uuid::new_v4().to_string();
    PersonRepository
        .swap_primary(&mut tx, team_id, person_id, &demoted_token, now)
        .await?;

    let after = TeamRepository
        .select_by_id_unsafe(&mut *tx, team_id)
        .await?;
    let project = ProjectRepository
        .select_unsafe(&mut *tx, project_id)
        .await?;

    if after.mail != before.mail {
        // The address of the new main contact has not been confirmed: a mail with a new
        // confirmation link goes there, the old link stops working.
        TeamRepository
            .reset_email_verification(&mut *tx, team_id)
            .await?;
        if let Some(new_mail) = &after.mail {
            ensure_invitation_allowed(&mut tx, new_mail, &now).await?;
            let share_config = ShareRepository.select(&mut *tx, project_id).await?;
            let (secret, hash) = new_verify_secret();
            TeamRepository
                .set_verify_secret_hash(&mut *tx, team_id, Some(&hash))
                .await?;
            EmailOutboxRepository
                .insert(
                    &mut *tx,
                    team_id,
                    new_mail,
                    EmailType::Invitation,
                    &InvitationMail {
                        team_name: after.name.clone(),
                        project_name: project.name.clone(),
                        project_id: Some(project.id),
                        access_token: after.access_token.clone(),
                        require_email_verification: share_config.require_email_verification,
                        verify_secret: Some(secret),
                    },
                    &now,
                )
                .await?;
        }
    }

    // The former main contact has a key of their own now; the mail brings the link.
    let mut demoted = old_primary;
    demoted.is_primary = false;
    demoted.access_token = Some(demoted_token);
    queue_invitation(&mut tx, &demoted, &after, project_id, now).await?;

    let changed_fields = after.get_changed_fields(&before);
    if !changed_fields.is_empty() {
        AuditLogRepository
            .insert(
                &mut *tx,
                team_id,
                if audit_user.is_some() {
                    AuditActorType::Admin
                } else {
                    AuditActorType::Participant
                },
                audit_user.as_deref(),
                AuditAction::Updated,
                &UpdateEntry { changed_fields },
                &now,
            )
            .await?;
    }
    tx.commit().await?;

    let mut promoted = new_primary;
    promoted.is_primary = true;
    promoted.access_token = None;
    promoted.edited = now;
    Ok(view(&promoted, access))
}
