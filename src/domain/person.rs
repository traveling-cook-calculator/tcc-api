use chrono::{DateTime, Utc};
use uuid::Uuid;

/// One human being of a team.
///
/// * The **main contact** (`is_primary`) registered the team and answers for it. It uses the team
///   key and has no key of its own (`access_token == None`).
/// * **Members** have a key of their own and complete their details themselves. Their dietary
///   information (health data, Art. 9 GDPR) can only be entered by the person with its own
///   consent: nobody can consent for somebody else, so the main contact can neither enter it for
///   a member nor see it.
#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub id: Uuid,
    pub team_id: Uuid,
    pub is_primary: bool,
    /// How the person is called (a first name is enough).
    pub name: String,
    pub mail: Option<String>,
    pub phone: Option<String>,
    pub diets: Option<String>,
    /// When the person consented to the processing of the dietary information and which version
    /// of the text it saw. Both are `None` without dietary information.
    pub diets_consent_at: Option<DateTime<Utc>>,
    pub diets_consent_version: Option<String>,
    pub access_token: Option<String>,
    pub created: DateTime<Utc>,
    pub edited: DateTime<Utc>,
}
