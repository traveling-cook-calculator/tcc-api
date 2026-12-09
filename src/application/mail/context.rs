//! Builds the context of a template from a queued row, at send time.
//!
//! The request handlers only queue the facts (team name, project name, token,
//! reason). Everything that depends on the deployment (links) or on the
//! current state (the route stops of a team) is resolved here, right before the
//! mail is sent: so a route mail always shows the plan as it is when it is
//! sent, and the links can change without touching queued rows.

use serde_json::Value;
use uuid::Uuid;

use super::templates::{
    AdminNotificationEmailContext, AdminNotificationKind, EmailLanguage, InvitationEmailContext,
    PersonInvitationEmailContext, RouteStopEmailContext, RouteUpdateEmailContext,
};
use super::theme::MailTheme;
use crate::{
    domain::mail::{
        AdminNotificationMail, AdminNotificationReason, EmailOutbox, EmailType, InvitationMail,
        PersonInvitationMail, RouteUpdateMail,
    },
    error::AppError,
    infrastructure::{
        Database,
        db::{
            CourseRepository, design::DesignRepository, plan::PlanRepository,
            sharing::ShareRepository, team::TeamRepository,
        },
    },
};

/// Deployment dependent parts of a mail.
#[derive(Debug, Clone)]
pub struct MailSettings {
    /// Origin (and path prefix) of the participant frontend, without trailing
    /// slash, e.g. `https://cookandrun.example.org`.
    pub team_deeplink_base_url: String,
    /// One line naming the operator (name, address, contact), shown in every footer.
    pub provider_line: Option<String>,
    /// Origin (and path prefix) of the admin frontend, e.g.
    /// `https://cookandrun.example.org/admin`.
    pub admin_team_link_base_url: String,
    /// Mails are written in this language (the project language setting no
    /// longer exists).
    pub default_language: EmailLanguage,
}

/// Why no context could be built.
#[derive(Debug)]
pub enum ContextError {
    /// The team (or project) the mail is about is gone: there is nobody to
    /// write to any more. The row is dropped, this is not an error.
    Gone,
    /// The queued data is unusable. Retrying does not help.
    Invalid(String),
    /// Database problem. Retrying may help.
    Temporary(AppError),
}

impl From<AppError> for ContextError {
    fn from(e: AppError) -> Self {
        ContextError::Temporary(e)
    }
}

/// Link for the participant. The token is placed in the URL fragment: it is
/// never sent to a server and does not end up in logs or referrer headers.
/// The link of a member of a team (own key in the fragment, never sent to a server).
pub fn build_person_deeplink_url(
    base_url: &str,
    project_id: &Uuid,
    team_id: &Uuid,
    person_id: &Uuid,
    access_token: &str,
) -> String {
    format!(
        "{}/project/{project_id}/team/{team_id}/person/{person_id}#token={access_token}",
        base_url.trim_end_matches('/')
    )
}

pub fn build_team_deeplink_url(
    base_url: &str,
    project_id: &Uuid,
    team_id: &Uuid,
    access_token: &str,
) -> String {
    format!(
        "{}/project/{project_id}/team/{team_id}#token={access_token}",
        base_url.trim_end_matches('/')
    )
}

/// The link in the invitation mail that confirms the address: the team link plus the secret
/// that exists nowhere else. The page reads both from the fragment.
pub fn build_verify_url(
    base_url: &str,
    project_id: &Uuid,
    team_id: &Uuid,
    access_token: &str,
    verify_secret: &str,
) -> String {
    format!(
        "{}/project/{project_id}/team/{team_id}#token={access_token}&verify={verify_secret}",
        base_url.trim_end_matches('/')
    )
}

/// Link for the organiser to a team (Keycloak login, no token).
pub fn build_admin_team_link_url(base_url: &str, project_id: &Uuid, team_id: &Uuid) -> String {
    format!(
        "{}/project/{project_id}/team/{team_id}",
        base_url.trim_end_matches('/')
    )
}

/// Link to the project, for a team that does not exist any more.
pub fn build_admin_project_link_url(base_url: &str, project_id: &Uuid) -> String {
    format!("{}/project/{project_id}", base_url.trim_end_matches('/'))
}

fn kind_and_summary(reason: AdminNotificationReason) -> (AdminNotificationKind, &'static str) {
    match reason {
        AdminNotificationReason::TeamRegestration => (
            AdminNotificationKind::Registration,
            "A new team registered through the registration link.",
        ),
        AdminNotificationReason::TeamUpdate => (
            AdminNotificationKind::Review,
            "The team changed data that you asked to review.",
        ),
        AdminNotificationReason::TeamCanceled => (
            AdminNotificationKind::Cancellation,
            "The team canceled its participation. Its diets, member count and address are already deleted; name, mail and phone remain until you confirm the cancellation (this deletes the team) or the retention period is over.",
        ),
    }
}

/// Resolves the project of a row: from the queued data, otherwise through the
/// team.
async fn project_of(
    db: &Database,
    row: &EmailOutbox,
    queued: Option<Uuid>,
) -> Result<Uuid, ContextError> {
    if let Some(id) = queued {
        return Ok(id);
    }
    let team_id = row.team_id.ok_or(ContextError::Gone)?;
    match TeamRepository.select_by_id_unsafe(&db.pool, &team_id).await {
        Ok(team) => Ok(team.project_id),
        Err(AppError::TeamNotFound(..)) => Err(ContextError::Gone),
        Err(e) => Err(e.into()),
    }
}

/// Everything that is the same in all mails: who the operator is, where the imprint and the
/// privacy notice are, and the colours. The templates do not hold any of it.
pub async fn build_context(
    db: &Database,
    settings: &MailSettings,
    row: &EmailOutbox,
) -> Result<Value, ContextError> {
    let (mut context, theme_project) = build_type_context(db, settings, row).await?;

    // Route mails wear the look of the active design; a project without one (or any other
    // mail) uses the look of the app.
    let theme = match theme_project {
        Some(project_id) => {
            let mut conn = db.pool.acquire().await.map_err(AppError::from)?;
            match DesignRepository.select_active(&mut conn, &project_id).await {
                Ok(Some(stored)) => MailTheme::from_design(&stored.design),
                Ok(None) => MailTheme::default(),
                // The colours are decoration: a design that cannot be read must not keep the
                // mail from being sent.
                Err(error) => {
                    tracing::warn!(project.id = %project_id, %error, "design unreadable, mail uses the default look");
                    MailTheme::default()
                }
            }
        }
        None => MailTheme::default(),
    };

    insert_common(&mut context, settings, &theme);
    Ok(context)
}

/// The keys the shared layout (header band, legal footer, colours) reads, added to the context of
/// every mail.
pub(crate) fn insert_common(context: &mut Value, settings: &MailSettings, theme: &MailTheme) {
    let Value::Object(map) = context else { return };
    let base = settings.team_deeplink_base_url.trim_end_matches('/');
    map.insert("app_name".into(), "Cook & Run".into());
    map.insert("imprint_url".into(), format!("{base}/impressum").into());
    map.insert("privacy_url".into(), format!("{base}/datenschutz").into());
    if let Some(line) = &settings.provider_line {
        map.insert("provider_line".into(), line.clone().into());
    }
    map.insert("theme_band_bg".into(), theme.band_bg.clone().into());
    map.insert("theme_band_text".into(), theme.band_text.clone().into());
    map.insert("theme_accent".into(), theme.accent.clone().into());
    map.insert("theme_on_accent".into(), theme.on_accent.clone().into());
    map.insert("theme_link".into(), theme.link.clone().into());
    map.insert(
        "theme_heading_font".into(),
        theme.heading_font.clone().into(),
    );
}

/// The context of the mail itself, and the project whose design gives the mail its colours.
async fn build_type_context(
    db: &Database,
    settings: &MailSettings,
    row: &EmailOutbox,
) -> Result<(Value, Option<Uuid>), ContextError> {
    let invalid = |e: serde_json::Error| ContextError::Invalid(format!("queued data: {e}"));
    let to_json = |e: serde_json::Error| ContextError::Invalid(format!("context: {e}"));

    match row.email_type {
        EmailType::Invitation => {
            let queued: InvitationMail =
                serde_json::from_value(row.context.clone()).map_err(invalid)?;
            let team_id = row.team_id.ok_or(ContextError::Gone)?;
            let project_id = project_of(db, row, queued.project_id).await?;
            // Whoever registered the team may not be the person the mail reaches (the organiser can
            // enter a team): the mail says who is responsible for the data (Art. 13/14 GDPR).
            let share = ShareRepository
                .select(&db.pool, &project_id)
                .await
                .map_err(|_| ContextError::Gone)?;
            serde_json::to_value(InvitationEmailContext {
                language: settings.default_language,
                organizer_name: share.organizer_name,
                organizer_email: share.organizer_email,
                team_name: queued.team_name,
                project_name: queued.project_name,
                deeplink_url: build_team_deeplink_url(
                    &settings.team_deeplink_base_url,
                    &project_id,
                    &team_id,
                    &queued.access_token,
                ),
                verify_url: queued.verify_secret.as_deref().map(|secret| {
                    build_verify_url(
                        &settings.team_deeplink_base_url,
                        &project_id,
                        &team_id,
                        &queued.access_token,
                        secret,
                    )
                }),
                requires_verification: queued.require_email_verification,
            })
            .map(|value| (value, None))
            .map_err(to_json)
        }

        EmailType::PersonInvitation => {
            let queued: PersonInvitationMail =
                serde_json::from_value(row.context.clone()).map_err(invalid)?;
            let team_id = row.team_id.ok_or(ContextError::Gone)?;
            let share = ShareRepository
                .select(&db.pool, &queued.project_id)
                .await
                .map_err(|_| ContextError::Gone)?;
            serde_json::to_value(PersonInvitationEmailContext {
                language: settings.default_language,
                person_name: queued.person_name,
                team_name: queued.team_name,
                project_name: queued.project_name,
                organizer_name: share.organizer_name,
                organizer_email: share.organizer_email,
                deeplink_url: build_person_deeplink_url(
                    &settings.team_deeplink_base_url,
                    &queued.project_id,
                    &team_id,
                    &queued.person_id,
                    &queued.access_token,
                ),
            })
            .map(|value| (value, None))
            .map_err(to_json)
        }

        EmailType::RouteUpdate => {
            let queued: RouteUpdateMail =
                serde_json::from_value(row.context.clone()).map_err(invalid)?;
            let team_id = row.team_id.ok_or(ContextError::Gone)?;
            let project_id = project_of(db, row, queued.project_id).await?;
            let stops = route_stops(db, &project_id, &team_id).await?;
            let token = TeamRepository
                .select_by_id_unsafe(&db.pool, &team_id)
                .await
                .map_err(|e| match e {
                    AppError::TeamNotFound(..) => ContextError::Gone,
                    other => other.into(),
                })?
                .access_token;
            serde_json::to_value(RouteUpdateEmailContext {
                language: settings.default_language,
                team_name: queued.team_name,
                project_name: queued.project_name,
                deeplink_url: build_team_deeplink_url(
                    &settings.team_deeplink_base_url,
                    &project_id,
                    &team_id,
                    &token,
                ),
                has_no_stops: stops.is_empty(),
                is_update: queued.is_update,
                stops,
            })
            .map(|value| (value, Some(project_id)))
            .map_err(to_json)
        }

        EmailType::AdminNotification => {
            let queued: AdminNotificationMail =
                serde_json::from_value(row.context.clone()).map_err(invalid)?;
            let project_id = project_of(db, row, queued.project_id).await?;
            let (kind, summary) = kind_and_summary(queued.reason);
            // a canceled-and-erased team has no page any more
            let team_exists = match row.team_id {
                Some(id) => TeamRepository
                    .select_by_id_unsafe(&db.pool, &id)
                    .await
                    .is_ok(),
                None => false,
            };
            let link = match (team_exists, row.team_id) {
                (true, Some(team_id)) => build_admin_team_link_url(
                    &settings.admin_team_link_base_url,
                    &project_id,
                    &team_id,
                ),
                _ => build_admin_project_link_url(&settings.admin_team_link_base_url, &project_id),
            };
            serde_json::to_value(AdminNotificationEmailContext {
                kind,
                team_name: queued.team_name,
                project_name: queued.project_name,
                admin_team_link_url: link,
                reason_summary: summary.to_string(),
            })
            .map(|value| (value, None))
            .map_err(to_json)
        }
    }
}

/// The stops of one team in plan order: course, time and the role of the team (cooking or
/// guest). Neither the name nor the address of another team is part of it: the mail stays in
/// the mailbox of the recipient, the details are shown in the plan behind the link.
async fn route_stops(
    db: &Database,
    project_id: &Uuid,
    team_id: &Uuid,
) -> Result<Vec<RouteStopEmailContext>, ContextError> {
    let Some(plan) = PlanRepository.select_unsafe(&db.pool, project_id).await? else {
        return Ok(Vec::new());
    };
    let mine: Vec<_> = plan
        .hosting_list
        .iter()
        .filter(|h| h.host == *team_id || h.guest_list.contains(team_id))
        .collect();
    if mine.is_empty() {
        return Ok(Vec::new());
    }

    let courses = CourseRepository
        .select_all_for_project_unsafe(&db.pool, project_id)
        .await?;

    let mut stops = Vec::with_capacity(mine.len());
    for (index, hosting) in mine.iter().enumerate() {
        let course = courses.iter().find(|c| c.id == hosting.name);
        stops.push(RouteStopEmailContext {
            order: index + 1,
            course_name: course.map(|c| c.name.clone()).unwrap_or_default(),
            course_time: course.map(|c| c.time.clone()).unwrap_or_default(),
            is_host: hosting.host == *team_id,
            is_guest: hosting.host != *team_id,
        });
    }
    Ok(stops)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_have_exactly_one_slash_and_keep_the_token_in_the_fragment() {
        let p = Uuid::nil();
        let t = Uuid::from_u128(1);
        let url = build_team_deeplink_url("https://app.example.org/", &p, &t, "tok");
        assert_eq!(
            url,
            format!("https://app.example.org/project/{p}/team/{t}#token=tok")
        );
        let (path, fragment) = url.split_once('#').unwrap();
        assert!(!path.contains("tok"), "the token must not be in the path");
        assert_eq!(fragment, "token=tok");
    }

    #[test]
    fn the_verify_link_adds_the_secret_to_the_fragment_only() {
        let p = Uuid::nil();
        let t = Uuid::from_u128(1);
        let url = build_verify_url("https://app.example.org", &p, &t, "tok", "sec");
        assert_eq!(
            url,
            format!("https://app.example.org/project/{p}/team/{t}#token=tok&verify=sec")
        );
        let (path, _) = url.split_once('#').unwrap();
        assert!(!path.contains("sec") && !path.contains("tok"));
        // the plain team link never carries the secret
        assert!(!build_team_deeplink_url("https://app.example.org", &p, &t, "tok").contains("sec"));
    }

    #[test]
    fn admin_links_carry_no_token() {
        let p = Uuid::nil();
        let t = Uuid::from_u128(1);
        let url = build_admin_team_link_url("https://app.example.org/admin", &p, &t);
        assert_eq!(
            url,
            format!("https://app.example.org/admin/project/{p}/team/{t}")
        );
        assert!(!url.contains('#'));
        assert_eq!(
            build_admin_project_link_url("https://app.example.org/admin/", &p),
            format!("https://app.example.org/admin/project/{p}")
        );
    }

    #[test]
    fn every_reason_has_a_kind_and_a_summary() {
        for reason in [
            AdminNotificationReason::TeamRegestration,
            AdminNotificationReason::TeamUpdate,
            AdminNotificationReason::TeamCanceled,
        ] {
            let (_, summary) = kind_and_summary(reason);
            assert!(!summary.is_empty());
        }
    }
}
