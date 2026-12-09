//! Email templates are loaded at runtime from the filesystem
//! (`EMAIL_TEMPLATES_DIR`, initialized once at startup) and are not embedded
//! within the Rust code — this allows them to be edited independently of a
//! Rust build. Changes to a file only take effect after a backend restart;
//! hot-reloading is intentionally not supported.
//!
//! # File Naming
//! `{template_name}.{part}` in `EMAIL_TEMPLATES_DIR` — e.g., `invitation.html`.
//! NO language segment in the file name: templates are completely language-agnostic
//! (pure structure + placeholders). The actual words/phrases for each language
//! are provided by `strings.rs` and merged in at render time — see the module
//! documentation there for translation logic.
//!
//! `{part}` is one of: `subject.txt` (subject line), `html`, or `txt`.
//!
//! # Placeholder Syntax
//! Intentionally limited — covers only what the three templates require, not a
//! general-purpose template engine:
//!
//! - `{{field}}` — substitute value from context. In `.html` files, values are
//!   automatically HTML-escaped (`&`, `<`, `>`, `"`, `'`); in `.txt` and
//!   `.subject.txt` files, raw values are inserted.
//! - `{{#if field}}...{{/if}}` — render block only if `field` exists in context and
//!   is "truthy" (`true`, non-empty string/array/object). Missing field, `false`,
//!   `null`, `""`, or `[]` → block is skipped.
//! - `{{#each field}}...{{/each}}` — iterates over an array. Inside the block,
//!   `{{subfield}}` placeholders resolve against the current array element first,
//!   falling back to outer context if not found. `{{@index}}` yields the 1-based index.
//!
//! **Explicitly NOT supported** (precalculate in the respective Rust context struct
//! if needed, rather than adding feature scope here):
//! - Nested field access like `{{a.b}}` — flat field names only.
//! - Conditions/comparisons like `{{#if role == "host"}}` — use a precomputed
//!   boolean field instead (see `RouteStopEmailContext`: `is_host`/`is_guest`
//!   instead of a comparable `role` string).
//! - Literal `{{` in text (always parsed as a tag start).

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::mail::EmailType;
use crate::error::AppError;

#[derive(Debug, Clone)]
pub struct RenderedEmail {
    pub subject: String,
    pub html_body: String,
    pub text_body: String,
}

/// Language for a participant email. Intentionally distinct from
/// `crate::plan::Language` to keep this module free of domain
/// dependencies — mapping (centralized: `plan_config.language`) occurs
/// when enqueueing in `email.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EmailLanguage {
    #[default]
    De,
    En,
}

// ========================================
// Context structures (stored 1:1 in email_outbox.context as JSON
// and used here solely for variable substitution)
// ========================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvitationEmailContext {
    #[serde(default)]
    pub language: EmailLanguage,
    pub team_name: String,
    pub project_name: String,
    /// Who is responsible for the event and the team's data, and where to ask about it.
    #[serde(default)]
    pub organizer_name: String,
    #[serde(default)]
    pub organizer_email: String,
    /// The team's own link (token only): manage the team. It cannot confirm the address.
    pub deeplink_url: String,
    /// The link that confirms the address (token AND secret). Only while the address is
    /// unconfirmed; this is the only place the secret appears.
    #[serde(default)]
    pub verify_url: Option<String>,
    pub requires_verification: bool,
}

/// The mail to a member of a team (see `PersonInvitationMail`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonInvitationEmailContext {
    #[serde(default)]
    pub language: EmailLanguage,
    pub person_name: String,
    pub team_name: String,
    pub project_name: String,
    /// Who is responsible for the event and the data, and where to ask about it.
    #[serde(default)]
    pub organizer_name: String,
    #[serde(default)]
    pub organizer_email: String,
    /// The member's own link (own key): see and change the own details, delete them.
    pub deeplink_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteStopEmailContext {
    pub order: usize,
    pub course_name: String,
    pub course_time: String,
    /// Precomputed booleans instead of a comparable "role" string —
    /// the engine does not support equality checks (see module documentation above).
    pub is_host: bool,
    pub is_guest: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteUpdateEmailContext {
    #[serde(default)]
    pub language: EmailLanguage,
    pub team_name: String,
    pub project_name: String,
    pub deeplink_url: String,
    /// An earlier route mail went to this team: subject and text say that this is an update.
    #[serde(default)]
    pub is_update: bool,
    pub stops: Vec<RouteStopEmailContext>,
    /// The engine has no "else": a flag for the empty case.
    #[serde(default)]
    pub has_no_stops: bool,
}

/// Distinguishes which event triggered the admin notification.
/// Controls the wording (headline/subject) in `email_strings.rs` — the
/// template structure itself remains identical for both events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdminNotificationKind {
    Review,
    Cancellation,
    Registration,
}

/// Documented contract for the expected JSON context (admin notifications
/// are hardcoded in English, hence no `language` field). Callers in
/// `db/team.rs` construct this JSON ad hoc, but use these exact field
/// names.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminNotificationEmailContext {
    pub kind: AdminNotificationKind,
    pub team_name: String,
    pub project_name: String,
    pub admin_team_link_url: String,
    pub reason_summary: String,
}

// ========================================
// Mini-Template-Engine
// ========================================

#[derive(Debug, Clone)]
enum Node {
    Text(String),
    Var(String),
    If(String, Vec<Node>),
    Each(String, Vec<Node>),
}

enum RawToken {
    Text(String),
    Var(String),
    IfStart(String),
    IfEnd,
    EachStart(String),
    EachEnd,
}

fn tokenize(source: &str) -> Result<Vec<RawToken>, AppError> {
    let mut tokens = Vec::new();
    let mut rest = source;
    loop {
        match rest.find("{{") {
            None => {
                if !rest.is_empty() {
                    tokens.push(RawToken::Text(rest.to_string()));
                }
                return Ok(tokens);
            }
            Some(start) => {
                if start > 0 {
                    tokens.push(RawToken::Text(rest[..start].to_string()));
                }
                let after_open = &rest[start + 2..];
                let end = after_open.find("}}").ok_or_else(|| {
                    AppError::InternalError(anyhow::anyhow!(
                        "Template-Fehler: '{{{{' ohne abschließendes '}}}}' "
                    ))
                })?;
                tokens.push(classify_tag(after_open[..end].trim())?);
                rest = &after_open[end + 2..];
            }
        }
    }
}

fn classify_tag(raw_tag: &str) -> Result<RawToken, AppError> {
    // Any whitespace (also a line break, which formatters like to insert)
    // may separate the keyword from the field name.
    let mut words = raw_tag.split_whitespace();
    let keyword = words.next().unwrap_or("");
    let field = words.collect::<Vec<_>>().join(" ");
    match keyword {
        "#if" if !field.is_empty() => Ok(RawToken::IfStart(field)),
        "/if" => Ok(RawToken::IfEnd),
        "#each" if !field.is_empty() => Ok(RawToken::EachStart(field)),
        "/each" => Ok(RawToken::EachEnd),
        "" => Err(AppError::InternalError(anyhow::anyhow!(
            "Template-Fehler: leerer Platzhalter '{{{{}}}}' "
        ))),
        // `#if` / `#each` without a field would silently become a variable
        // named "#if": refuse instead
        "#if" | "#each" => Err(AppError::InternalError(anyhow::anyhow!(
            "Template-Fehler: '{keyword}' ohne Feldname"
        ))),
        _ => Ok(RawToken::Var(raw_tag.trim().to_string())),
    }
}

fn parse_nodes(
    tokens: &mut std::iter::Peekable<std::vec::IntoIter<RawToken>>,
    closing: Option<&'static str>,
) -> Result<Vec<Node>, AppError> {
    let mut nodes = Vec::new();
    loop {
        match tokens.next() {
            None => {
                return match closing {
                    None => Ok(nodes),
                    Some(tag) => Err(AppError::InternalError(anyhow::anyhow!(
                        "Template-Fehler: fehlender schließender Tag für '{{{{#{tag} ...}}}}'"
                    ))),
                };
            }
            Some(RawToken::Text(t)) => nodes.push(Node::Text(t)),
            Some(RawToken::Var(v)) => nodes.push(Node::Var(v)),
            Some(RawToken::IfStart(field)) => {
                nodes.push(Node::If(field, parse_nodes(tokens, Some("if"))?));
            }
            Some(RawToken::EachStart(field)) => {
                nodes.push(Node::Each(field, parse_nodes(tokens, Some("each"))?));
            }
            Some(RawToken::IfEnd) => {
                if closing == Some("if") {
                    return Ok(nodes);
                }
                return Err(AppError::InternalError(anyhow::anyhow!(
                    "Template-Fehler: unerwartetes '{{{{/if}}}}' ohne passenden Start-Tag"
                )));
            }
            Some(RawToken::EachEnd) => {
                if closing == Some("each") {
                    return Ok(nodes);
                }
                return Err(AppError::InternalError(anyhow::anyhow!(
                    "Template-Fehler: unerwartetes '{{{{/each}}}}' ohne passenden Start-Tag"
                )));
            }
        }
    }
}

fn parse_template(source: &str) -> Result<Vec<Node>, AppError> {
    let tokens = tokenize(source)?;
    parse_nodes(&mut tokens.into_iter().peekable(), None)
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn resolve<'a>(scopes: &[&'a Value], key: &str) -> Option<&'a Value> {
    scopes.iter().rev().find_map(|scope| scope.get(key))
}

fn is_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Number(_)) => true,
    }
}

fn value_to_string(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}

fn render_nodes(nodes: &[Node], scopes: &[&Value], escape: bool, out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(t) => out.push_str(t),
            Node::Var(path) => {
                let rendered = value_to_string(resolve(scopes, path));
                if escape {
                    out.push_str(&escape_html(&rendered));
                } else {
                    out.push_str(&rendered);
                }
            }
            Node::If(field, inner) => {
                if is_truthy(resolve(scopes, field)) {
                    render_nodes(inner, scopes, escape, out);
                }
            }
            Node::Each(field, inner) => {
                if let Some(Value::Array(items)) = resolve(scopes, field) {
                    for (idx, item) in items.iter().enumerate() {
                        let index_scope = serde_json::json!({ "@index": idx + 1 });
                        let mut item_scopes = scopes.to_vec();
                        item_scopes.push(&index_scope);
                        item_scopes.push(item);
                        render_nodes(inner, &item_scopes, escape, out);
                    }
                }
            }
        }
    }
}

// ========================================
// Registry
// ========================================

/// The frame every mail shares: header band before the content, legal footer after it.
#[derive(Debug)]
struct CompiledLayout {
    html_head: Vec<Node>,
    html_foot: Vec<Node>,
    text_foot: Vec<Node>,
}

#[derive(Debug)]
struct CompiledTemplate {
    subject: Vec<Node>,
    html: Vec<Node>,
    text: Vec<Node>,
}

/// Templates sind sprachunabhängig — ein Eintrag pro EmailType.
#[derive(Debug, Default)]
pub struct EmailTemplates {
    templates: HashMap<EmailType, CompiledTemplate>,
    layout: Option<CompiledLayout>,
}

fn base_name(email_type: EmailType) -> &'static str {
    match email_type {
        EmailType::Invitation => "invitation",
        EmailType::RouteUpdate => "route_update",
        EmailType::AdminNotification => "admin_notification",
        EmailType::PersonInvitation => "person_invitation",
    }
}

fn lang_attr(language: EmailLanguage) -> &'static str {
    match language {
        EmailLanguage::De => "de",
        EmailLanguage::En => "en",
    }
}

fn read_and_parse(dir: &Path, prefix: &str, suffix: &str) -> Result<Vec<Node>, AppError> {
    let path = dir.join(format!("{prefix}.{suffix}"));
    let source = std::fs::read_to_string(&path).map_err(|e| {
        AppError::InternalError(anyhow::anyhow!(
            "Konnte E-Mail-Template nicht lesen: {} ({e})",
            path.display()
        ))
    })?;
    parse_template(&source)
}

/// Merges raw data context and translated text modules into a flat
/// object and appends `lang_attr` for the `<html lang="...">` attribute
/// (accessibility) — set automatically, not a vocabulary field from
/// `email_strings.rs`.
fn merge_context(data: &Value, strings: Value, language: EmailLanguage) -> Value {
    let mut map = match data {
        Value::Object(m) => m.clone(),
        _ => serde_json::Map::new(),
    };
    if let Value::Object(string_map) = strings {
        map.extend(string_map);
    }
    map.insert(
        "lang_attr".to_string(),
        Value::String(lang_attr(language).to_string()),
    );
    Value::Object(map)
}

impl EmailTemplates {
    /// Loads and compiles all templates once from `dir` (one file set
    /// per `EmailType`, language-agnostic). Called at application startup —
    /// if a template fails to load or compile, the backend will not start.
    pub fn load_from_dir(dir: &Path) -> Result<Self, AppError> {
        let all_types = [
            EmailType::Invitation,
            EmailType::RouteUpdate,
            EmailType::AdminNotification,
            EmailType::PersonInvitation,
        ];

        let mut templates = HashMap::new();
        for email_type in all_types {
            let prefix = base_name(email_type);
            let compiled = CompiledTemplate {
                subject: read_and_parse(dir, prefix, "subject.txt")?,
                html: read_and_parse(dir, prefix, "html")?,
                text: read_and_parse(dir, prefix, "txt")?,
            };
            templates.insert(email_type, compiled);
        }
        let layout = CompiledLayout {
            html_head: read_and_parse(dir, "layout_head", "html")?,
            html_foot: read_and_parse(dir, "layout_foot", "html")?,
            text_foot: read_and_parse(dir, "layout_foot", "txt")?,
        };
        Ok(EmailTemplates {
            templates,
            layout: Some(layout),
        })
    }

    /// Renders subject, HTML, and text versions. Language for participant
    /// emails is read from `context["language"]` (fallback: De); for
    /// `AdminNotification`, it is strictly forced to English.
    pub fn render(
        &self,
        email_type: EmailType,
        context: &Value,
    ) -> Result<RenderedEmail, AppError> {
        let language = if email_type == EmailType::AdminNotification {
            EmailLanguage::En
        } else {
            context
                .get("language")
                .and_then(|v| serde_json::from_value::<EmailLanguage>(v.clone()).ok())
                .unwrap_or_default()
        };

        let compiled = self.templates.get(&email_type).ok_or_else(|| {
            AppError::InternalError(anyhow::anyhow!(
                "Kein Template geladen für {email_type:?} — EMAIL_TEMPLATES_DIR prüfen"
            ))
        })?;

        let strings = super::strings::strings_for(email_type, language, context);
        let merged = merge_context(context, strings, language);

        let scopes = [&merged];
        let mut subject = String::new();
        render_nodes(&compiled.subject, &scopes, false, &mut subject);
        // head + content + foot: the legal footer and the look are the same for every mail
        let mut html_body = String::new();
        if let Some(layout) = &self.layout {
            render_nodes(&layout.html_head, &scopes, true, &mut html_body);
        }
        render_nodes(&compiled.html, &scopes, true, &mut html_body);
        if let Some(layout) = &self.layout {
            render_nodes(&layout.html_foot, &scopes, true, &mut html_body);
        }
        let mut text_body = String::new();
        render_nodes(&compiled.text, &scopes, false, &mut text_body);
        if let Some(layout) = &self.layout {
            render_nodes(&layout.text_foot, &scopes, false, &mut text_body);
        }

        // The subject holds a team name, which is typed by a guest: no line break may get into a
        // header (header injection).
        let subject: String = subject
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();

        Ok(RenderedEmail {
            subject: subject.trim().to_string(),
            html_body,
            text_body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("email_templates")
    }

    /// Every file is parsed on its own, so a failure names the file.
    #[test]
    fn every_shipped_template_file_compiles() {
        for prefix in ["invitation", "route_update", "admin_notification"] {
            for suffix in ["subject.txt", "html", "txt"] {
                read_and_parse(&dir(), prefix, suffix)
                    .unwrap_or_else(|e| panic!("{prefix}.{suffix}: {e}"));
            }
        }
    }

    #[test]
    fn the_templates_render_with_the_contexts_the_code_builds() {
        let templates = EmailTemplates::load_from_dir(&dir()).expect("load");

        let invitation = serde_json::to_value(InvitationEmailContext {
            language: EmailLanguage::De,
            organizer_name: "Veranstalter <b>Org</b>".into(),
            organizer_email: "org@example.org".into(),
            team_name: "Die <b>Köche</b>".into(),
            project_name: "Cook & Run".into(),
            deeplink_url: "https://app.example.org/project/p/team/t#token=abc".into(),
            verify_url: Some(
                "https://app.example.org/project/p/team/t#token=abc&verify=sec".into(),
            ),
            requires_verification: true,
        })
        .unwrap();
        let mail = templates
            .render(EmailType::Invitation, &invitation)
            .unwrap();
        assert!(mail.text_body.contains("#token=abc"));
        assert!(mail.html_body.contains("#token=abc"));
        assert!(!mail.subject.is_empty());
        // HTML is escaped, text is not
        assert!(mail.html_body.contains("&lt;b&gt;"));
        assert!(!mail.html_body.contains("<b>Köche"));

        let route = serde_json::to_value(RouteUpdateEmailContext {
            language: EmailLanguage::En,
            team_name: "T".into(),
            project_name: "P".into(),
            deeplink_url: "https://x/y#token=z".into(),
            has_no_stops: false,
            is_update: false,
            stops: vec![
                RouteStopEmailContext {
                    order: 1,
                    course_name: "Starter".into(),
                    course_time: "18:00".into(),
                    is_host: true,
                    is_guest: false,
                },
                RouteStopEmailContext {
                    order: 2,
                    course_name: "Main".into(),
                    course_time: "20:00".into(),
                    is_host: false,
                    is_guest: true,
                },
            ],
        })
        .unwrap();
        let mail = templates.render(EmailType::RouteUpdate, &route).unwrap();
        assert!(mail.text_body.contains("Starter"));
        // the route mail carries times and roles, never the address of another team
        assert!(mail.text_body.contains("18:00"));
        assert!(!mail.text_body.contains("Street"));

        for kind in [
            AdminNotificationKind::Review,
            AdminNotificationKind::Cancellation,
            AdminNotificationKind::Registration,
        ] {
            let admin = serde_json::to_value(AdminNotificationEmailContext {
                kind,
                team_name: "T".into(),
                project_name: "P".into(),
                admin_team_link_url: "https://x/admin/project/p".into(),
                reason_summary: "why".into(),
            })
            .unwrap();
            let mail = templates
                .render(EmailType::AdminNotification, &admin)
                .unwrap();
            assert!(mail.text_body.contains("https://x/admin/project/p"));
            assert!(mail.subject.contains("T"));
        }
    }

    #[test]
    fn broken_templates_are_rejected_not_rendered() {
        assert!(parse_template("{{#if a}}x").is_err());
        assert!(parse_template("x{{/if}}").is_err());
        assert!(parse_template("{{#each a}}{{/if}}").is_err());
        assert!(parse_template("{{#if}}x{{/if}}").is_err());
    }

    #[test]
    fn a_line_break_after_the_keyword_is_fine() {
        let nodes = parse_template("{{#if\n   flag}}yes{{/if}}").expect("parse");
        let mut out = String::new();
        let ctx = serde_json::json!({"flag": true});
        render_nodes(&nodes, &[&ctx], false, &mut out);
        assert_eq!(out, "yes");
    }

    /// What every mail owes its reader, whatever it is about: the language of the page, the
    /// operator, the way to the imprint and the privacy notice, the reason it was sent, a text
    /// version with the same content, and nothing left over from the template.
    #[test]
    fn every_mail_carries_the_frame_the_law_and_accessibility_ask_for() {
        use crate::application::mail::context::{MailSettings, insert_common};
        use crate::application::mail::theme::MailTheme;

        let settings = MailSettings {
            team_deeplink_base_url: "https://app.example.org".into(),
            provider_line: Some("Max Muster, Musterstraße 1, 12345 Musterstadt".into()),
            admin_team_link_base_url: "https://app.example.org/admin".into(),
            default_language: EmailLanguage::De,
        };
        let templates = EmailTemplates::load_from_dir(&dir()).expect("load");
        let invitation = |language, verify: Option<&str>| {
            let mut value = serde_json::to_value(InvitationEmailContext {
                language,
                organizer_name: "Veranstalterin".into(),
                organizer_email: "org@example.org".into(),
                team_name: "Die Köche".into(),
                project_name: "Cook & Run 2026".into(),
                deeplink_url: "https://app.example.org/project/p/team/t#token=abc".into(),
                verify_url: verify.map(str::to_string),
                requires_verification: true,
            })
            .unwrap();
            insert_common(&mut value, &settings, &MailTheme::default());
            value
        };
        let route = {
            let mut value = serde_json::to_value(RouteUpdateEmailContext {
                language: EmailLanguage::De,
                team_name: "Die Köche".into(),
                project_name: "Cook & Run 2026".into(),
                deeplink_url: "https://app.example.org/project/p/team/t#token=abc".into(),
                has_no_stops: false,
                is_update: true,
                stops: vec![RouteStopEmailContext {
                    order: 1,
                    course_name: "Vorspeise".into(),
                    course_time: "18:00".into(),
                    is_host: true,
                    is_guest: false,
                }],
            })
            .unwrap();
            insert_common(&mut value, &settings, &MailTheme::default());
            value
        };
        let admin = {
            let mut value = serde_json::to_value(AdminNotificationEmailContext {
                kind: AdminNotificationKind::Cancellation,
                team_name: "T".into(),
                project_name: "P".into(),
                admin_team_link_url: "https://app.example.org/admin/project/p".into(),
                reason_summary: "why".into(),
            })
            .unwrap();
            insert_common(&mut value, &settings, &MailTheme::default());
            value
        };

        let cases = [
            (
                EmailType::Invitation,
                invitation(
                    EmailLanguage::De,
                    Some("https://app.example.org/project/p/team/t#token=abc&verify=sec"),
                ),
                "de",
            ),
            (
                EmailType::Invitation,
                invitation(EmailLanguage::En, None),
                "en",
            ),
            (EmailType::RouteUpdate, route, "de"),
            (EmailType::AdminNotification, admin, "en"),
        ];
        for (kind, context, lang) in cases {
            let mail = templates.render(kind, &context).unwrap();
            let (html, text) = (&mail.html_body, &mail.text_body);
            let label = format!("{kind:?}/{lang}");
            assert!(
                html.contains(&format!("<html lang=\"{lang}\"")),
                "{label}: language"
            );
            for body in [html, text] {
                assert!(
                    body.contains("https://app.example.org/impressum"),
                    "{label}: imprint"
                );
                assert!(
                    body.contains("https://app.example.org/datenschutz"),
                    "{label}: privacy"
                );
                assert!(
                    body.contains("Max Muster, Musterstraße 1"),
                    "{label}: operator"
                );
                assert!(
                    !body.contains("{{") && !body.contains("}}"),
                    "{label}: unfilled placeholder"
                );
            }
            // a plain-text alternative with the same links
            assert!(!text.contains('<'), "{label}: text has markup");
            // structure for assistive technology
            assert!(html.contains("<h1"), "{label}: heading");
            assert!(html.contains("<title>"), "{label}: title");
            assert!(
                html.contains("role=\"presentation\""),
                "{label}: layout tables marked"
            );
            assert!(
                !html.contains("<img"),
                "{label}: no image the content depends on"
            );
            // no link that only says "click here"
            assert!(
                !html.to_lowercase().contains(">hier<") && !html.to_lowercase().contains(">here<"),
                "{label}"
            );
        }

        // the confirmation link is in the HTML and the text of the first mail, the plain team link
        // never carries the secret
        let mail = templates
            .render(
                EmailType::Invitation,
                &invitation(
                    EmailLanguage::De,
                    Some("https://app.example.org/project/p/team/t#token=abc&verify=sec"),
                ),
            )
            .unwrap();
        assert!(mail.text_body.contains("#token=abc&verify=sec"));
        assert!(mail.html_body.contains("#token=abc&amp;verify=sec"));
        let no_secret = templates
            .render(EmailType::Invitation, &invitation(EmailLanguage::De, None))
            .unwrap();
        assert!(
            !no_secret.text_body.contains("verify=") && !no_secret.html_body.contains("verify=")
        );

        // preview files for a visual check: MAIL_PREVIEW_DIR=/tmp/mails cargo test ...
        if let Ok(dir) = std::env::var("MAIL_PREVIEW_DIR") {
            std::fs::create_dir_all(&dir).unwrap();
            for (name, kind, ctx) in [(
                "invitation",
                EmailType::Invitation,
                invitation(
                    EmailLanguage::De,
                    Some("https://app.example.org/project/p/team/t#token=abc&verify=sec"),
                ),
            )] {
                let mail = templates.render(kind, &ctx).unwrap();
                std::fs::write(format!("{dir}/{name}.html"), &mail.html_body).unwrap();
                std::fs::write(format!("{dir}/{name}.txt"), &mail.text_body).unwrap();
            }
        }
    }

    #[test]
    fn the_member_mail_has_the_own_link_and_the_organiser_and_no_other_data() {
        let templates =
            EmailTemplates::load_from_dir(std::path::Path::new("email_templates")).unwrap();
        for language in [EmailLanguage::De, EmailLanguage::En] {
            let context = serde_json::to_value(PersonInvitationEmailContext {
                language,
                person_name: "Anna".into(),
                team_name: "Die Köche".into(),
                project_name: "Cook & Run".into(),
                organizer_name: "Orga".into(),
                organizer_email: "orga@example.org".into(),
                deeplink_url: "https://app.example/project/p/team/t/person/x#token=abc".into(),
            })
            .unwrap();
            let mail = templates
                .render(EmailType::PersonInvitation, &context)
                .unwrap();
            for text in [&mail.text_body, &mail.html_body] {
                assert!(text.contains("#token=abc"));
                assert!(text.contains("Anna") && text.contains("Die Köche"));
                assert!(text.contains("Orga") && text.contains("orga@example.org"));
            }
            assert!(mail.subject.contains("Cook & Run"));
        }
    }
}
