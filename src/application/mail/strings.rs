//! Translated text modules (i18n strings) for email templates. These values are
//! merged into the template context prior to rendering (see
//! `email_templates::EmailTemplates::render`) — as a result, the template files
//! themselves (.html/.txt/.subject.txt) contain NO language-specific text,
//! only structure and placeholders. This guarantees a consistent layout across
//! all languages.
//!
//! Adding a new language = add a new match arm here, no template file modification needed.
//! Adding a new text module = add it here AND in the corresponding template placeholder.

use serde_json::{Value, json};

use super::templates::EmailLanguage;
use crate::domain::mail::EmailType;

pub fn strings_for(email_type: EmailType, language: EmailLanguage, context: &Value) -> Value {
    let mut strings = match email_type {
        EmailType::Invitation => invitation_strings(language),
        EmailType::RouteUpdate => route_update_strings(language),
        EmailType::AdminNotification => {
            let kind = context
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("review");
            admin_notification_strings(kind)
        }
    };
    // wording of the frame (header band and legal footer) that every mail has
    if let (Value::Object(own), Value::Object(common)) = (&mut strings, common_strings(email_type, language)) {
        for (key, value) in common {
            own.entry(key).or_insert(value);
        }
    }
    strings
}

/// The footer: why the mail was sent, who sends it and where the imprint and the privacy
/// notice are. Operator, imprint and privacy links come from the context (see `context.rs`).
fn common_strings(email_type: EmailType, language: EmailLanguage) -> Value {
    if email_type == EmailType::AdminNotification {
        // organiser notifications are English only
        return json!({
            "footer_reason_prefix": "You receive this message because this address is set as the notification address of the project",
            "footer_reason_suffix": ". It was sent automatically; please do not reply.",
            "provider_label": "Operator",
            "imprint_label": "Legal notice",
            "privacy_label": "Privacy notice",
            "footer_privacy_note": "How personal data is processed is described in the privacy notice.",
            "footer_links_label": "Legal information",
        });
    }
    match language {
        EmailLanguage::De => json!({
            "footer_reason_prefix": "Diese E-Mail betrifft die Anmeldung zu",
            "footer_reason_suffix": ". Sie wurde automatisch versendet, weil bei der Anmeldung diese E-Mail-Adresse angegeben wurde. Bitte antwortet nicht auf diese Nachricht.",
            "provider_label": "Betreiber",
            "imprint_label": "Impressum",
            "privacy_label": "Datenschutzerklärung",
            "footer_privacy_note": "Wie eure Daten verarbeitet werden, steht in der Datenschutzerklärung.",
            "footer_links_label": "Rechtliche Hinweise",
        }),
        EmailLanguage::En => json!({
            "footer_reason_prefix": "This message is about the registration for",
            "footer_reason_suffix": ". It was sent automatically because this address was given at registration. Please do not reply.",
            "provider_label": "Operator",
            "imprint_label": "Legal notice",
            "privacy_label": "Privacy notice",
            "footer_privacy_note": "How your data is processed is described in the privacy notice.",
            "footer_links_label": "Legal information",
        }),
    }
}

fn invitation_strings(language: EmailLanguage) -> Value {
    match language {
        EmailLanguage::De => json!({
            "subject_prefix": "Euer Team für",
            "subject_suffix": " ist angelegt",
            "heading_prefix": "Euer Team ist angemeldet:",
            "greeting_prefix": "Hallo",
            "intro": "euer Team wurde angelegt.",
            "pending_title": "Noch zu tun: E-Mail-Adresse bestätigen",
            "pending_text": "Erst wenn ihr diese Adresse bestätigt habt, ist die Anmeldung vollständig.",
            "pending_required": "Ohne Bestätigung werdet ihr unter Umständen nicht zugelassen.",
            "verify_button": "E-Mail-Adresse bestätigen",
            "manage_text": "Über diesen Link seht und ändert ihr eure Angaben und könnt das Team absagen:",
            "manage_button": "Team verwalten",
            "keep_note": "Bewahrt diese E-Mail gut auf. Der Link ist euer persönlicher Zugang zum Team, gebt ihn nicht weiter.",
            "fallback_note": "Falls ein Button nicht funktioniert, kopiert den Link in euren Browser:",
            "verify_link_label": "Link zum Bestätigen",
            "manage_link_label": "Link zum Team",
            "ignore_note": "Ihr wisst nichts von dieser Anmeldung? Dann ignoriert diese E-Mail. Ohne Bestätigung bleibt die Adresse unbestätigt.",
        }),
        EmailLanguage::En => json!({
            "subject_prefix": "Your team for",
            "subject_suffix": " has been created",
            "heading_prefix": "Your team is registered:",
            "greeting_prefix": "Hi",
            "intro": "your team has been created.",
            "pending_title": "Still to do: confirm your email address",
            "pending_text": "The registration is only complete once you have confirmed this address.",
            "pending_required": "Without confirmation your team may not be admitted.",
            "verify_button": "Confirm email address",
            "manage_text": "Use this link to see and change your details, or to cancel the team:",
            "manage_button": "Manage team",
            "keep_note": "Keep this email safe. The link is your personal access to the team, do not share it.",
            "fallback_note": "If a button does not work, copy the link into your browser:",
            "verify_link_label": "Link to confirm",
            "manage_link_label": "Link to the team",
            "ignore_note": "You do not know about this registration? Then ignore this email. Without confirmation the address stays unconfirmed.",
        }),
    }
}

fn route_update_strings(language: EmailLanguage) -> Value {
    match language {
        EmailLanguage::De => json!({
            "subject_prefix": "Eure Route für",
            "subject_suffix": " wurde aktualisiert",
            "heading_prefix": "Eure Route für",
            "intro_prefix": "Hallo",
            "intro_suffix": ", euer Plan wurde aktualisiert. So sieht euer Abend aus:",
            "table_caption": "Eure Route im Überblick",
            "col_time": "Uhrzeit",
            "col_course": "Gang",
            "col_role": "Rolle",
            "col_where": "Gastgeber und Adresse",
            "role_host_label": "Ihr seid Gastgeber",
            "role_guest_label": "Ihr seid zu Gast",
            "time_suffix": " Uhr",
            "no_stops_text": "Für euer Team gibt es noch keine Stationen.",
            "button_label": "Plan im Browser ansehen",
            "fallback_note": "Falls der Button nicht funktioniert, kopiert den Link in euren Browser:",
        }),
        EmailLanguage::En => json!({
            "subject_prefix": "Your route for",
            "subject_suffix": " has been updated",
            "heading_prefix": "Your route for",
            "intro_prefix": "Hi",
            "intro_suffix": ", your plan has been updated. This is your evening:",
            "table_caption": "Your route at a glance",
            "col_time": "Time",
            "col_course": "Course",
            "col_role": "Role",
            "col_where": "Host and address",
            "role_host_label": "You are hosting",
            "role_guest_label": "You are a guest",
            "time_suffix": "",
            "no_stops_text": "There are no stops for your team yet.",
            "button_label": "View plan in the browser",
            "fallback_note": "If the button does not work, copy the link into your browser:",
        }),
    }
}

fn admin_notification_strings(kind: &str) -> Value {
    match kind {
        "cancellation" => json!({
            "subject_middle": "was canceled",
            "heading": "Team canceled",
            "intro_prefix": "Team",
            "intro_middle": " in ",
            "intro_suffix": " was canceled by the participant:",
            "button_label": "View team",
        }),
        "registration" => json!({
            "subject_middle": "registered",
            "heading": "New team registered",
            "intro_prefix": "Team",
            "intro_middle": " registered for ",
            "intro_suffix": ":",
            "button_label": "View team",
        }),
        // "review" und jeder unbekannte Wert — konservativer Fallback
        _ => json!({
            "subject_middle": "needs review",
            "heading": "Team needs review",
            "intro_prefix": "Team",
            "intro_middle": " in ",
            "intro_suffix": " made changes that require review:",
            "button_label": "View team",
        }),
    }
}
