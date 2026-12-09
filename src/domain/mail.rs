use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct EmailOutbox {
    pub id: Uuid,
    /// The team the mail is about (`None` for rows that were written without
    /// one). Needed to look up the project at send time.
    pub team_id: Option<Uuid>,
    pub recipient_email: String,
    pub email_type: EmailType,
    pub context: serde_json::Value,
    pub status: EmailStatus,
    pub attempts: i32,
    pub last_error: Option<String>,
    pub next_attempt_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub sent_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EmailType {
    Invitation,
    RouteUpdate,
    AdminNotification,
    /// A member of a team gets the link to complete his or her own details.
    PersonInvitation,
}

#[derive(Debug, Clone)]
pub enum EmailStatus {
    Pending,
    Sent,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum AdminNotificationReason {
    TeamRegestration,
    TeamUpdate,
    TeamCanceled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteUpdateMail {
    pub team_name: String,
    pub project_name: String,
    /// A route mail went to this team before: this one is an update and says so.
    #[serde(default)]
    pub is_update: bool,
    /// Needed to build the links at send time. Optional so that rows that
    /// were queued before this field existed can still be read.
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

/// The mail to a member of a team: the team (or its main contact) entered the address, the member
/// completes the details with the own key, in particular the dietary information that nobody
/// else can consent to.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonInvitationMail {
    pub person_name: String,
    pub team_name: String,
    pub project_name: String,
    pub project_id: Uuid,
    pub person_id: Uuid,
    /// The member's own key. Part of the link, removed from the row once the mail is sent.
    pub access_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminNotificationMail {
    pub team_name: String,
    pub project_name: String,
    /// Needed to build the links at send time. Optional so that rows that
    /// were queued before this field existed can still be read.
    #[serde(default)]
    pub project_id: Option<Uuid>,
    pub reason: AdminNotificationReason,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvitationMail {
    pub team_name: String,
    pub project_name: String,
    /// Needed to build the links at send time. Optional so that rows that
    /// were queued before this field existed can still be read.
    #[serde(default)]
    pub project_id: Option<Uuid>,
    pub access_token: String,
    pub require_email_verification: bool,
    /// Secret of the confirmation link (only while the address is unconfirmed). It exists in
    /// the mail only: the team's own page cannot confirm the address without it. Rows queued
    /// before this field existed have none.
    #[serde(default)]
    pub verify_secret: Option<String>,
}
