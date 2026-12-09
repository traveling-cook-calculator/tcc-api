use std::fmt::Debug;
use std::fmt::Display;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::domain::address::Address;

#[derive(Debug, Clone)]
pub struct Team {
    pub id: Uuid,
    pub project_id: Uuid,
    pub created_by_user: Option<String>,
    pub name: String,
    pub created: DateTime<Utc>,
    pub edited: DateTime<Utc>,
    pub address: Address,
    pub mail: Option<String>,
    pub phone: Option<String>,
    pub members: Option<u32>,
    pub diets: Option<String>,
    pub status: TeamStatus,
    pub canceled_at: Option<DateTime<Utc>>,
    pub cancel_reason: Option<String>,
    pub access_token: String,
    pub email_verified_at: Option<DateTime<Utc>>,
    pub verification_resend_count: u32,
    pub last_route_hash: Option<String>,
    /// When the team agreed to the processing of its dietary information (Art. 9 Abs. 2 lit. a
    /// GDPR) and which version of the consent text it saw. Both are cleared with the diets.
    pub diets_consent_at: Option<DateTime<Utc>>,
    pub diets_consent_version: Option<String>,
    /// When the team confirmed the age condition of the event.
    pub adult_confirmed_at: Option<DateTime<Utc>>,
    /// Name of the main contact person (the person who registered the team); the contact data
    /// above (`mail`, `phone`, `diets` and the consent record) belongs to that person and is stored
    /// in the table `person`. `None`: the team name serves as the name.
    pub contact_name: Option<String>,
}

const EMPTY: &str = "–";

fn show<T: Display>(v: &T) -> String {
    v.to_string()
}

fn show_dbg<T: Debug>(v: &T) -> String {
    format!("{v:?}")
}

/// Dietary information is health data (Art. 9 GDPR): the audit log records THAT it changed,
/// never WHAT it was. Otherwise withdrawing the consent would leave a copy behind.
fn redact_opt<T>(v: &Option<T>) -> String {
    if v.is_some() { "[redacted]" } else { EMPTY }.to_owned()
}

fn show_opt<T: Display>(v: &Option<T>) -> String {
    v.as_ref()
        .map_or_else(|| EMPTY.to_owned(), ToString::to_string)
}

impl Team {
    pub(crate) fn has_field(&self, required_field: &RequiredField) -> bool {
        match required_field {
            RequiredField::Mail => self.mail.as_deref().is_some_and(|mail| !mail.is_empty()),
            RequiredField::Phone => self.phone.as_deref().is_some_and(|phone| !phone.is_empty()),
            RequiredField::Members => self.members.is_some(),
            RequiredField::Diets => self.diets.as_deref().is_some_and(|diets| !diets.is_empty()),
        }
    }

    pub(crate) fn get_changed_fields(&self, other: &Self) -> Vec<(String, String, String)> {
        let mut changed = Vec::new();

        macro_rules! diff {
            ($field:ident, $fmt:path) => {
                if self.$field != other.$field {
                    changed.push((
                        stringify!($field).to_string(),
                        $fmt(&self.$field),
                        $fmt(&other.$field),
                    ));
                }
            };
        }

        diff!(name, show);
        diff!(address, show_dbg);
        diff!(mail, show_opt);
        diff!(phone, show_opt);
        diff!(contact_name, show_opt);
        diff!(members, show_opt);
        diff!(diets, redact_opt);
        diff!(status, show_dbg);

        changed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamStatus {
    Active,
    Review,
    Canceled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamSortOption {
    NameAsc,
    NameDesc,
    CreatedAsc,
    CreatedDesc,
}

#[derive(Debug, Clone)]
pub struct Note {
    pub id: Uuid,
    pub headline: String,
    pub content: String,
    pub created: DateTime<Utc>,
}

/// How often a team may ask for its invitation mail again.
pub const MAX_GUEST_VERIFICATION_RESENDS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequiredField {
    Mail,
    Phone,
    Members,
    Diets,
}

impl Display for RequiredField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let field = match self {
            RequiredField::Mail => "mail",
            RequiredField::Phone => "phone",
            RequiredField::Members => "members",
            RequiredField::Diets => "diets",
        };
        f.write_str(field)
    }
}

/// The language the registration page of a share link opens in. The guest can still switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShareLanguage {
    De,
    #[default]
    En,
}

#[derive(Debug, Clone)]
pub struct ShareTeamConfig {
    pub invite_text: String,
    /// Language the share link opens in.
    pub default_language: ShareLanguage,
    pub require_email_verification: bool,
    pub default_needs_check: bool,
    /// Optional details a guest may enter (name and address are always part of a team).
    pub allowed_fields: Vec<RequiredField>,
    /// Details a guest must enter. Always a subset of `allowed_fields`.
    pub required_fields: Vec<RequiredField>,
    pub max_teams: Option<u8>,
    pub registration_deadline: Option<DateTime<Utc>>,
    pub edit_deadline: Option<DateTime<Utc>>,
    /// Details whose change puts the team into review. Subset of `allowed_fields`.
    pub review_trigger_fields: Vec<RequiredField>,
    pub notify_admin_on_review: bool,
    pub notify_admin_on_create: bool,
    pub notify_admin_on_cancel: bool,
    /// Who is responsible for the event: shown to the guests (Art. 13 Abs. 1 lit. a GDPR).
    pub organizer_name: String,
    pub organizer_email: String,
    pub organizer_address: Option<String>,
    /// Participation is only for adults; a guest has to confirm it when registering.
    pub require_adult: bool,
    pub created: DateTime<Utc>,
}

impl ShareTeamConfig {
    /// Whether a guest may enter / see this detail.
    pub fn allows(&self, field: RequiredField) -> bool {
        self.allowed_fields.contains(&field)
    }

    /// Rules the three settings must obey, checked whenever the organiser saves them:
    /// what is required or triggers a review must be something the guest may enter at all, and
    /// a required mail verification needs a mail address (otherwise a team could never edit).
    pub fn check_consistency(&self) -> Result<(), String> {
        for (label, fields) in [
            ("required_fields", &self.required_fields),
            ("review_trigger_fields", &self.review_trigger_fields),
        ] {
            if let Some(field) = fields.iter().find(|field| !self.allows(**field)) {
                return Err(format!(
                    "{label} may only contain allowed fields, but '{field}' is not allowed"
                ));
            }
        }
        // Dietary information is health data. The consent to it has to be voluntary (Art. 7
        // Abs. 4 GDPR), so it can never be made a condition of the registration.
        if self.required_fields.contains(&RequiredField::Diets) {
            return Err(
                "'diets' can not be required: the consent to health data is voluntary".to_string(),
            );
        }
        if self.require_email_verification && !self.required_fields.contains(&RequiredField::Mail) {
            return Err("require_email_verification needs 'mail' in required_fields".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(allowed: &[RequiredField], required: &[RequiredField]) -> ShareTeamConfig {
        ShareTeamConfig {
            invite_text: "x".into(),
            default_language: ShareLanguage::default(),
            require_email_verification: false,
            default_needs_check: false,
            allowed_fields: allowed.to_vec(),
            required_fields: required.to_vec(),
            max_teams: None,
            registration_deadline: None,
            edit_deadline: None,
            review_trigger_fields: vec![],
            notify_admin_on_review: false,
            notify_admin_on_create: false,
            notify_admin_on_cancel: false,
            organizer_name: "Organiser".into(),
            organizer_email: "organiser@example.org".into(),
            organizer_address: None,
            require_adult: true,
            created: Utc::now(),
        }
    }

    #[test]
    fn required_must_be_allowed() {
        assert!(
            config(&[RequiredField::Phone], &[RequiredField::Phone])
                .check_consistency()
                .is_ok()
        );
        assert!(
            config(&[], &[RequiredField::Phone])
                .check_consistency()
                .is_err()
        );
    }

    #[test]
    fn review_trigger_must_be_allowed() {
        let mut c = config(&[RequiredField::Diets], &[]);
        c.review_trigger_fields = vec![RequiredField::Phone];
        assert!(c.check_consistency().is_err());
        c.review_trigger_fields = vec![RequiredField::Diets];
        assert!(c.check_consistency().is_ok());
    }

    #[test]
    fn mail_verification_needs_a_required_mail() {
        let mut c = config(&[RequiredField::Mail], &[]);
        c.require_email_verification = true;
        assert!(c.check_consistency().is_err());
        c.required_fields = vec![RequiredField::Mail];
        assert!(c.check_consistency().is_ok());
    }
}
