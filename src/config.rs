//! Configuration from the environment, read once at startup.
//!
//! * `APP_ENV=production` switches to strict mode: the settings that must be
//!   chosen consciously (database, auth server, CORS origin) have no default,
//!   unsafe switches (`DISABLE_RATE_LIMIT`) are refused and URLs must use
//!   https. The service does not start with a bad configuration instead of
//!   running with a dangerous default.
//! * In development the old defaults still apply, so `cargo run` keeps
//!   working.
//!
//! Problems are collected first and reported together; messages that should
//! appear in the log are kept in `warnings` because the logger is only set up
//! after the configuration has been read.

use std::time::Duration;

use axum::http::HeaderValue;

use crate::domain::retention::RetentionPolicy;

const DEFAULT_DATABASE_URL: &str = "postgresql://postgres:password123@localhost:5432/tcc_db";
const DEFAULT_ADDR: &str = "0.0.0.0:3000";
const DEFAULT_ALLOW_ORIGIN: &str = "http://localhost:8080";
const DEFAULT_AUTH_DOMAIN: &str = "http://localhost:8081";
const DEFAULT_AUTH_REALM: &str = "tcc-realm";
const DEFAULT_AUTH_AUDIENCE: &str = "http://api.localhost";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Development,
    Production,
}

impl Environment {
    pub fn as_str(self) -> &'static str {
        match self {
            Environment::Development => "development",
            Environment::Production => "production",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpTls {
    /// Plain connection upgraded with STARTTLS (port 587). The default.
    StartTls,
    /// TLS from the first byte (port 465).
    Tls,
    /// No encryption. Only for a local test server (Mailpit) and refused in
    /// production.
    None,
}

/// Settings of the mail worker. `None` in `Config::mail` = mails are queued
/// but not sent.
#[derive(Clone)]
pub struct MailConfig {
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_tls: SmtpTls,
    pub smtp_username: Option<String>,
    pub smtp_password: Option<String>,
    pub sender: String,
    pub templates_dir: String,
    pub team_deeplink_base_url: String,
    /// One line that names the operator of the service (name, postal address, contact) for the
    /// footer of every mail, next to the links to the imprint and the privacy notice.
    pub provider_line: Option<String>,
    pub admin_team_link_base_url: String,
    pub english: bool,
    pub poll_interval: Duration,
    pub batch_size: i64,
    pub lease_seconds: i64,
    pub max_attempts: i32,
}

#[derive(Clone)]
pub struct Config {
    pub environment: Environment,
    pub addr: String,
    pub database_url: String,
    pub db_max_connections: u32,
    pub db_acquire_timeout: Duration,
    /// Upper bound for a single statement (protects the pool from runaway
    /// queries).
    pub db_statement_timeout: Duration,
    pub auth_domain: String,
    pub auth_realm: String,
    pub auth_audience: String,
    /// How often the signing keys of the auth server are re-read.
    pub jwks_refresh: Duration,
    pub allow_origins: Vec<HeaderValue>,
    /// Requests per second a client address may send permanently (the bucket refills this
    /// fast), and how many it may send in one burst.
    pub rate_limit_per_second: u64,
    pub rate_limit_burst: u32,
    /// Stricter bucket for the routes of the public team flow that cost something (create a
    /// team, send / confirm a mail, cancel): requests per MINUTE and burst.
    pub rate_limit_sensitive_per_minute: u64,
    pub rate_limit_sensitive_burst: u32,
    /// Number of reverse proxies in front of the service that append to
    /// `X-Forwarded-For`. 0 = the peer address of the connection is used and
    /// the header is ignored.
    pub trusted_proxy_hops: usize,
    /// Invitation mails per recipient address and hour (abuse protection of
    /// the public registration).
    pub invitations_per_address_per_hour: i64,
    pub request_timeout: Duration,
    /// Maximum number of requests that are processed at the same time.
    pub max_concurrent_requests: usize,
    pub hsts: bool,
    pub retention: RetentionPolicy,
    pub mail: Option<MailConfig>,
    /// Messages for the log (the logger does not exist yet when they arise).
    pub warnings: Vec<String>,
    /// Maximum number of projects a user can create
    pub max_projects_per_user: u32,
}

// Never print secrets (the database URL contains the password).
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("environment", &self.environment)
            .field("addr", &self.addr)
            .field("auth_domain", &self.auth_domain)
            .field("auth_realm", &self.auth_realm)
            .field("allow_origins", &self.allow_origins)
            .field("mail_enabled", &self.mail.is_some())
            .finish_non_exhaustive()
    }
}

/// `true` for 1/true/yes/on (case-insensitive). Anything else is `false`, in
/// particular "false" and "0" (the former check `.is_ok()` treated every set
/// value as true).
pub fn parse_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// For switches that were historically "on when the variable is set at all"
/// (`DISABLE_RATE_LIMIT`): every value turns the switch on, except the
/// explicit "off" words. So `DISABLE_RATE_LIMIT=1`, `=true` and even an empty
/// `DISABLE_RATE_LIMIT=` keep working, while `=false` finally means false. In
/// production an "on" value is refused at startup, so the lenient reading can
/// only fail safe.
pub fn switch_value_is_on(value: &str) -> bool {
    !matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "no" | "off"
    )
}

struct Reader<'a> {
    vars: &'a dyn Fn(&str) -> Option<String>,
    problems: Vec<String>,
    warnings: Vec<String>,
}

impl<'a> Reader<'a> {
    fn get(&self, name: &str) -> Option<String> {
        (self.vars)(name).filter(|v| !v.trim().is_empty())
    }

    fn flag(&self, name: &str, default: bool) -> bool {
        self.get(name).map_or(default, |v| parse_bool(&v))
    }

    fn number<T: std::str::FromStr>(&mut self, name: &str, default: T) -> T {
        match self.get(name) {
            None => default,
            Some(v) => match v.trim().parse::<T>() {
                Ok(n) => n,
                Err(_) => {
                    self.problems.push(format!("{name} is not a valid number"));
                    default
                }
            },
        }
    }

    /// A setting that has a development default and is mandatory in production.
    fn required_in_production(
        &mut self,
        production: bool,
        name: &str,
        development_default: &str,
    ) -> String {
        match self.get(name) {
            Some(v) => v,
            None if production => {
                self.problems
                    .push(format!("{name} must be set in production"));
                development_default.to_string()
            }
            None => {
                self.warnings.push(format!(
                    "{name} not set, using the development default '{}'",
                    if name == "DATABASE_URL" {
                        "<built-in>"
                    } else {
                        development_default
                    }
                ));
                development_default.to_string()
            }
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Config, Vec<String>> {
        Self::from_lookup(&|name| std::env::var(name).ok())
    }

    /// Separate from `from_env` so that tests do not have to touch the
    /// process environment.
    pub fn from_lookup(vars: &dyn Fn(&str) -> Option<String>) -> Result<Config, Vec<String>> {
        let mut r = Reader {
            vars,
            problems: Vec::new(),
            warnings: Vec::new(),
        };

        let environment = match r.get("APP_ENV").as_deref().map(str::to_ascii_lowercase) {
            None => Environment::Development,
            Some(v) if v == "production" || v == "prod" => Environment::Production,
            Some(v) if v == "development" || v == "dev" => Environment::Development,
            Some(other) => {
                r.problems.push(format!(
                    "APP_ENV must be 'production' or 'development', got '{other}'"
                ));
                Environment::Development
            }
        };
        let production = environment == Environment::Production;

        let database_url =
            r.required_in_production(production, "DATABASE_URL", DEFAULT_DATABASE_URL);
        let auth_domain = r.required_in_production(production, "AUTH_DOMAIN", DEFAULT_AUTH_DOMAIN);
        let auth_realm = r.required_in_production(production, "AUTH_REALM", DEFAULT_AUTH_REALM);
        let auth_audience =
            r.required_in_production(production, "AUTH_AUDIENCE", DEFAULT_AUTH_AUDIENCE);
        let addr = r.get("ADDR").unwrap_or_else(|| DEFAULT_ADDR.to_string());

        if production {
            if !auth_domain.starts_with("https://") {
                r.problems
                    .push("AUTH_DOMAIN must use https in production".to_string());
            }
            if database_url.contains("password123") {
                r.problems
                    .push("DATABASE_URL contains the well-known development password".to_string());
            }
        }

        // CORS: the development origin is only added outside of production.
        let mut allow_origins: Vec<HeaderValue> = Vec::new();
        if !production {
            allow_origins.push(HeaderValue::from_static(DEFAULT_ALLOW_ORIGIN));
        }
        match r.get("ALLOW_ORIGIN") {
            Some(list) => {
                // comma separated list of origins
                for origin in list.split(',').map(str::trim).filter(|o| !o.is_empty()) {
                    if origin == "*" {
                        r.problems.push(
                            "ALLOW_ORIGIN must list explicit origins, '*' is not allowed"
                                .to_string(),
                        );
                        continue;
                    }
                    if production && !origin.starts_with("https://") {
                        r.problems.push(format!(
                            "ALLOW_ORIGIN '{origin}' must use https in production"
                        ));
                        continue;
                    }
                    match origin.parse::<HeaderValue>() {
                        Ok(v) => allow_origins.push(v),
                        Err(_) => r
                            .problems
                            .push(format!("ALLOW_ORIGIN '{origin}' is not a valid origin")),
                    }
                }
            }
            None if production => r
                .problems
                .push("ALLOW_ORIGIN must be set in production".to_string()),
            None => r.warnings.push(format!(
                "ALLOW_ORIGIN not set, only '{DEFAULT_ALLOW_ORIGIN}' is allowed"
            )),
        }

        let rate_limit_disabled = (r.vars)("DISABLE_RATE_LIMIT")
            .map(|v| switch_value_is_on(&v))
            .unwrap_or(false);
        let (
            rate_limit_per_second,
            rate_limit_burst,
            rate_limit_sensitive_per_minute,
            rate_limit_sensitive_burst,
        ) = if rate_limit_disabled {
            if production {
                r.problems
                    .push("DISABLE_RATE_LIMIT is not allowed in production".to_string());
            } else {
                r.warnings
                    .push("DISABLE_RATE_LIMIT is set: rate limiting is off".to_string());
            }
            (1_000u64, 10_000u32, 60_000u64, 10_000u32)
        } else {
            (
                r.number("RATE_LIMIT_PER_SECOND", 50u64),
                r.number("RATE_LIMIT_BURST", 200u32),
                r.number("RATE_LIMIT_SENSITIVE_PER_MINUTE", 20u64),
                r.number("RATE_LIMIT_SENSITIVE_BURST", 15u32),
            )
        };
        if rate_limit_per_second == 0
            || rate_limit_burst == 0
            || rate_limit_sensitive_per_minute == 0
            || rate_limit_sensitive_burst == 0
        {
            r.problems.push(
                "the RATE_LIMIT_* values (PER_SECOND, BURST, SENSITIVE_PER_MINUTE, SENSITIVE_BURST) must be greater than 0"
                    .into(),
            );
        }

        // Same switch as the other limits: with DISABLE_RATE_LIMIT (tests,
        // development) many registrations reuse one address.
        let invitations_per_address_per_hour = if rate_limit_disabled {
            100_000
        } else {
            r.number("INVITATIONS_PER_ADDRESS_PER_HOUR", 5i64).max(1)
        };

        let trusted_proxy_hops =
            r.number("TRUSTED_PROXY_HOPS", if production { 1usize } else { 0 });

        let mut retention = RetentionPolicy::default();
        retention.enabled = r.flag("RETENTION_ENABLED", true);
        retention.dry_run = r.flag("RETENTION_DRY_RUN", false);
        retention.interval_secs = r.number("RETENTION_INTERVAL_SECONDS", retention.interval_secs);
        retention.batch_size = r.number("RETENTION_BATCH_SIZE", retention.batch_size);
        retention.participant_data_days = r.number(
            "RETENTION_PARTICIPANT_DATA_DAYS",
            retention.participant_data_days,
        );
        retention.participant_max_age_days = r.number(
            "RETENTION_PARTICIPANT_MAX_AGE_DAYS",
            retention.participant_max_age_days,
        );
        retention.canceled_team_days =
            r.number("RETENTION_CANCELED_TEAM_DAYS", retention.canceled_team_days);
        retention.project_days = r.number("RETENTION_PROJECT_DAYS", retention.project_days);
        retention.outbox_sent_days =
            r.number("RETENTION_OUTBOX_SENT_DAYS", retention.outbox_sent_days);
        retention.outbox_failed_days =
            r.number("RETENTION_OUTBOX_FAILED_DAYS", retention.outbox_failed_days);
        retention.outbox_pending_days = r.number(
            "RETENTION_OUTBOX_PENDING_DAYS",
            retention.outbox_pending_days,
        );
        retention.orphan_audit_days =
            r.number("RETENTION_ORPHAN_AUDIT_DAYS", retention.orphan_audit_days);
        if let Err(e) = retention.validate() {
            r.problems.push(e);
        }
        if production && !retention.enabled {
            r.warnings.push(
                "RETENTION_ENABLED=false: personal data is NOT deleted automatically".to_string(),
            );
        }

        // --- Mail worker ---------------------------------------------------
        let mail_disabled = r.flag("EMAIL_DISABLED", false);
        let mail = if mail_disabled {
            if production {
                r.warnings
                    .push("EMAIL_DISABLED=true: mails are queued but never sent".to_string());
            }
            None
        } else {
            match (r.get("SMTP_HOST"), r.get("EMAIL_SENDER_ADDRESS")) {
                (Some(smtp_host), Some(sender)) => {
                    if sender.parse::<lettre::message::Mailbox>().is_err() {
                        r.problems
                            .push("EMAIL_SENDER_ADDRESS is not a valid e-mail address".to_string());
                    }
                    let smtp_tls =
                        match r.get("SMTP_TLS").map(|v| v.to_ascii_lowercase()).as_deref() {
                            None | Some("starttls") => SmtpTls::StartTls,
                            Some("tls") => SmtpTls::Tls,
                            Some("none") => {
                                if production {
                                    r.problems.push(
                                        "SMTP_TLS=none is not allowed in production".to_string(),
                                    );
                                }
                                SmtpTls::None
                            }
                            Some(other) => {
                                r.problems.push(format!(
                                    "SMTP_TLS must be starttls, tls or none, got '{other}'"
                                ));
                                SmtpTls::StartTls
                            }
                        };
                    let default_port = match smtp_tls {
                        SmtpTls::Tls => 465u16,
                        _ => 587u16,
                    };
                    let team = r.required_in_production(
                        production,
                        "TEAM_DEEPLINK_BASE_URL",
                        "http://localhost:5173",
                    );
                    let admin = r.required_in_production(
                        production,
                        "ADMIN_TEAM_LINK_BASE_URL",
                        "http://localhost:5173/admin",
                    );
                    if production {
                        for (name, value) in [
                            ("TEAM_DEEPLINK_BASE_URL", &team),
                            ("ADMIN_TEAM_LINK_BASE_URL", &admin),
                        ] {
                            if !value.starts_with("https://") {
                                r.problems
                                    .push(format!("{name} must use https in production"));
                            }
                        }
                    }
                    let english = matches!(
                        r.get("EMAIL_DEFAULT_LANGUAGE")
                            .map(|v| v.to_ascii_lowercase())
                            .as_deref(),
                        Some("en") | Some("english")
                    );
                    Some(MailConfig {
                        smtp_host,
                        smtp_port: r.number("SMTP_PORT", default_port),
                        smtp_tls,
                        smtp_username: r.get("SMTP_USERNAME"),
                        smtp_password: r.get("SMTP_PASSWORD"),
                        sender,
                        templates_dir: r
                            .get("EMAIL_TEMPLATES_DIR")
                            .unwrap_or_else(|| "./email_templates".to_string()),
                        team_deeplink_base_url: team,
                        provider_line: r
                            .get("MAIL_PROVIDER_LINE")
                            .map(|line| line.trim().to_string())
                            .filter(|line| !line.is_empty()),
                        admin_team_link_base_url: admin,
                        english,
                        poll_interval: Duration::from_secs(
                            r.number("EMAIL_WORKER_POLL_INTERVAL_SECONDS", 10u64).max(1),
                        ),
                        batch_size: r.number("EMAIL_WORKER_BATCH_SIZE", 10i64).clamp(1, 500),
                        lease_seconds: r.number("EMAIL_WORKER_LEASE_SECONDS", 120i64).max(10),
                        max_attempts: r.number("EMAIL_WORKER_MAX_ATTEMPTS", 5i32).clamp(1, 20),
                    })
                }
                _ if production => {
                    r.problems.push(
                        "SMTP_HOST and EMAIL_SENDER_ADDRESS must be set in production \
                         (or EMAIL_DISABLED=true to run without sending mails)"
                            .to_string(),
                    );
                    None
                }
                _ => {
                    r.warnings.push(
                        "SMTP_HOST and/or EMAIL_SENDER_ADDRESS not set: mails are queued but never sent"
                            .to_string(),
                    );
                    None
                }
            }
        };

        let db_max_connections = r.number("DB_MAX_CONNECTIONS", 10u32);
        let db_acquire_timeout = r.number("DB_ACQUIRE_TIMEOUT_SECONDS", 5u64);
        let db_statement_timeout = r.number("DB_STATEMENT_TIMEOUT_SECONDS", 15u64);
        let jwks_refresh = r.number("JWKS_REFRESH_SECONDS", 600u64);
        let request_timeout = r.number("REQUEST_TIMEOUT_SECONDS", 30u64);
        let max_concurrent_requests = r.number("MAX_CONCURRENT_REQUESTS", 512usize);
        if db_max_connections == 0 || max_concurrent_requests == 0 {
            r.problems.push(
                "DB_MAX_CONNECTIONS and MAX_CONCURRENT_REQUESTS must be greater than 0".into(),
            );
        }

        let hsts = r.flag("HSTS", production);

        if !r.problems.is_empty() {
            return Err(r.problems);
        }

        Ok(Config {
            environment,
            addr,
            database_url,
            db_max_connections,
            db_acquire_timeout: Duration::from_secs(db_acquire_timeout),
            db_statement_timeout: Duration::from_secs(db_statement_timeout),
            auth_domain,
            auth_realm,
            auth_audience,
            jwks_refresh: Duration::from_secs(jwks_refresh.max(30)),
            allow_origins,
            rate_limit_per_second,
            rate_limit_burst,
            rate_limit_sensitive_per_minute,
            rate_limit_sensitive_burst,
            trusted_proxy_hops,
            invitations_per_address_per_hour,
            request_timeout: Duration::from_secs(request_timeout.max(1)),
            max_concurrent_requests,
            hsts,
            retention,
            mail,
            warnings: r.warnings,
            max_projects_per_user: if rate_limit_disabled { u32::MAX } else { 255 },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn load(pairs: &[(&str, &str)]) -> Result<Config, Vec<String>> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(&|name| map.get(name).cloned())
    }

    fn production_base() -> Vec<(&'static str, &'static str)> {
        vec![
            ("APP_ENV", "production"),
            ("DATABASE_URL", "postgresql://app:s3cret@db:5432/tcc"),
            ("AUTH_DOMAIN", "https://id.example.org"),
            ("AUTH_REALM", "tcc"),
            ("AUTH_AUDIENCE", "tcc-api"),
            ("ALLOW_ORIGIN", "https://app.example.org"),
            ("SMTP_HOST", "smtp.example.org"),
            ("EMAIL_SENDER_ADDRESS", "noreply@example.org"),
            ("TEAM_DEEPLINK_BASE_URL", "https://app.example.org"),
            ("ADMIN_TEAM_LINK_BASE_URL", "https://app.example.org/admin"),
        ]
    }

    #[test]
    fn development_works_without_any_variable() {
        let c = load(&[]).unwrap();
        assert_eq!(c.environment, Environment::Development);
        assert_eq!(c.allow_origins.len(), 1);
        assert!(!c.hsts);
    }

    #[test]
    fn production_needs_explicit_settings() {
        let problems = load(&[("APP_ENV", "production")]).unwrap_err();
        for name in [
            "DATABASE_URL",
            "AUTH_DOMAIN",
            "AUTH_REALM",
            "AUTH_AUDIENCE",
            "ALLOW_ORIGIN",
        ] {
            assert!(
                problems.iter().any(|p| p.contains(name)),
                "{name}: {problems:?}"
            );
        }
    }

    #[test]
    fn a_complete_production_configuration_is_accepted() {
        let c = load(&production_base()).unwrap();
        assert_eq!(c.environment, Environment::Production);
        // the localhost origin is not part of production
        assert_eq!(c.allow_origins.len(), 1);
        assert!(c.hsts);
        assert_eq!(c.trusted_proxy_hops, 1);
    }

    #[test]
    fn unsafe_production_settings_are_refused() {
        let mut v = production_base();
        v.push(("DISABLE_RATE_LIMIT", "true"));
        assert!(
            load(&v)
                .unwrap_err()
                .iter()
                .any(|p| p.contains("DISABLE_RATE_LIMIT"))
        );

        let mut v = production_base();
        v.retain(|(k, _)| *k != "AUTH_DOMAIN");
        v.push(("AUTH_DOMAIN", "http://id.example.org"));
        assert!(load(&v).unwrap_err().iter().any(|p| p.contains("https")));

        let mut v = production_base();
        v.retain(|(k, _)| *k != "ALLOW_ORIGIN");
        v.push(("ALLOW_ORIGIN", "*"));
        assert!(load(&v).is_err());
    }

    #[test]
    fn production_refuses_to_run_without_mail_unless_that_is_explicit() {
        let mut v = production_base();
        v.retain(|(k, _)| *k != "SMTP_HOST");
        assert!(
            load(&v)
                .unwrap_err()
                .iter()
                .any(|p| p.contains("SMTP_HOST"))
        );
        v.push(("EMAIL_DISABLED", "true"));
        let c = load(&v).unwrap();
        assert!(c.mail.is_none());
        assert!(c.warnings.iter().any(|w| w.contains("EMAIL_DISABLED")));
    }

    #[test]
    fn unencrypted_smtp_is_only_allowed_outside_production() {
        let mut v = production_base();
        v.push(("SMTP_TLS", "none"));
        assert!(load(&v).unwrap_err().iter().any(|p| p.contains("SMTP_TLS")));
        let c = load(&[
            ("SMTP_HOST", "localhost"),
            ("EMAIL_SENDER_ADDRESS", "a@b.de"),
            ("SMTP_TLS", "none"),
            ("SMTP_PORT", "1025"),
        ])
        .unwrap();
        assert_eq!(c.mail.unwrap().smtp_tls, SmtpTls::None);
    }

    #[test]
    fn mail_links_must_use_https_in_production() {
        let mut v = production_base();
        v.retain(|(k, _)| *k != "TEAM_DEEPLINK_BASE_URL");
        v.push(("TEAM_DEEPLINK_BASE_URL", "http://app.example.org"));
        assert!(
            load(&v)
                .unwrap_err()
                .iter()
                .any(|p| p.contains("TEAM_DEEPLINK_BASE_URL"))
        );
    }

    #[test]
    fn the_rate_limit_switch_keeps_its_historic_meaning() {
        // set at all = on (what the project's .env, CI and old docs rely on)
        for on in ["true", "1", "yes", "TRUE", "", "anything"] {
            let c = load(&[("DISABLE_RATE_LIMIT", on)]).unwrap();
            assert_eq!(c.rate_limit_per_second, 1_000, "{on:?}");
            assert_eq!(c.invitations_per_address_per_hour, 100_000, "{on:?}");
        }
        // only the explicit off words turn it off
        for off in ["false", "0", "no", "OFF"] {
            let c = load(&[("DISABLE_RATE_LIMIT", off)]).unwrap();
            assert_eq!(c.rate_limit_per_second, 50, "{off:?}");
            assert_eq!(c.invitations_per_address_per_hour, 5, "{off:?}");
        }
        // an empty value in production is refused, like any other "on"
        let mut v = production_base();
        v.push(("DISABLE_RATE_LIMIT", ""));
        // (the switch reads the raw variable, so an empty value counts as "on")
        assert!(load(&v).is_err());
    }

    #[test]
    fn disable_rate_limit_false_does_not_disable_it() {
        let c = load(&[("DISABLE_RATE_LIMIT", "false")]).unwrap();
        assert_eq!(c.rate_limit_per_second, 50);
    }

    #[test]
    fn debug_output_does_not_contain_the_database_password() {
        let c = load(&production_base()).unwrap();
        assert!(!format!("{c:?}").contains("s3cret"));
    }

    #[test]
    fn broken_numbers_are_reported() {
        assert!(load(&[("RETENTION_PROJECT_DAYS", "abc")]).is_err());
    }
}
