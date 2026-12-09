mod api;
mod application;
mod config;
pub mod domain;
pub mod error;
pub mod infrastructure;
mod jobs;
#[cfg(test)]
mod log_safety_tests;
mod rate_limit;
mod telemetry;

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    body::Body,
    http::{HeaderName, HeaderValue, Response},
    middleware::from_fn,
};
use opentelemetry::KeyValue;
use reqwest::{
    Method, StatusCode,
    header::{AUTHORIZATION, CONTENT_TYPE, ETAG, IF_MATCH, IF_NONE_MATCH, RETRY_AFTER},
};
use tokio::sync::watch;
use tower_governor::{GovernorError, GovernorLayer};
use tower_http::{
    catch_panic::CatchPanicLayer, cors::CorsLayer, set_header::SetResponseHeaderLayer,
    timeout::TimeoutLayer,
};
use tracing::{error, info, warn};

use crate::{
    api::{
        DesignLimits,
        auth::{ACCESS_TOKEN_HEADER, AuthState, PERSON_TOKEN_HEADER},
    },
    config::Config,
    infrastructure::{Database, db::PoolSettings},
    telemetry::{Telemetry, metrics::metrics},
};

#[derive(Clone)]
struct AppState {
    auth: AuthState,
    db: Database,
    /// Rate limits (in the memory of this pod) and decode backpressure of the
    /// design endpoints.
    design_limits: DesignLimits,
    /// Set when the shutdown begins: readiness turns to "down" so that the
    /// load balancer stops sending new requests while running ones finish.
    shutting_down: Arc<AtomicBool>,
    /// Stricter per-address limit for the public routes of the team flow that cost something.
    strict_limit: rate_limit::LimitConfig,
}

/// Responds to a request that was rejected by the rate limiter in the same
/// JSON shape as every other error, and counts it.
fn rate_limit_response(error: GovernorError) -> Response<Body> {
    metrics()
        .rate_limited
        .add(1, &[KeyValue::new("scope", "ip")]);
    match error {
        GovernorError::TooManyRequests { wait_time, headers } => {
            let mut response = Response::new(Body::from(r#"{"error":"Too many requests"}"#));
            *response.status_mut() = StatusCode::TOO_MANY_REQUESTS;
            if let Some(headers) = headers {
                *response.headers_mut() = headers;
            }
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(wait_time.max(1)));
            response
        }
        other => {
            warn!(error = %other, "Rate limiter could not identify the client");
            let mut response = Response::new(Body::from(r#"{"error":"Internal Server Error"}"#));
            *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            response
        }
    }
}

/// Builds the SMTP transport and the templates and starts the worker. Fails
/// (and with it the start) if the templates are broken or the SMTP host is
/// invalid: better than discovering it when the first mail is due.
fn start_mail_worker(
    mail: &config::MailConfig,
    db: Database,
    shutdown: watch::Receiver<bool>,
) -> Result<(), String> {
    use lettre::{
        AsyncSmtpTransport, Tokio1Executor, transport::smtp::authentication::Credentials,
    };

    use crate::application::mail::{
        context::MailSettings,
        templates::{EmailLanguage, EmailTemplates},
        worker::{self, EmailWorker, EmailWorkerConfig},
    };

    let templates = EmailTemplates::load_from_dir(std::path::Path::new(&mail.templates_dir))
        .map_err(|e| format!("e-mail templates: {e}"))?;
    let sender: lettre::message::Mailbox = mail
        .sender
        .parse()
        .map_err(|e| format!("EMAIL_SENDER_ADDRESS: {e}"))?;

    let builder = match mail.smtp_tls {
        config::SmtpTls::StartTls => {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&mail.smtp_host)
        }
        config::SmtpTls::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(&mail.smtp_host),
        config::SmtpTls::None => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(
            &mail.smtp_host,
        )),
    }
    .map_err(|e| format!("SMTP_HOST: {e}"))?;
    let mut builder = builder
        .port(mail.smtp_port)
        .timeout(Some(Duration::from_secs(20)));
    if let (Some(user), Some(pass)) = (&mail.smtp_username, &mail.smtp_password) {
        builder = builder.credentials(Credentials::new(user.clone(), pass.clone()));
    }

    worker::spawn(
        EmailWorker {
            db,
            templates: Arc::new(templates),
            transport: builder.build(),
            sender,
            settings: MailSettings {
                team_deeplink_base_url: mail.team_deeplink_base_url.clone(),
                provider_line: mail.provider_line.clone(),
                admin_team_link_base_url: mail.admin_team_link_base_url.clone(),
                default_language: if mail.english {
                    EmailLanguage::En
                } else {
                    EmailLanguage::De
                },
            },
            config: EmailWorkerConfig {
                poll_interval: mail.poll_interval,
                batch_size: mail.batch_size,
                lease_seconds: mail.lease_seconds,
                max_attempts: mail.max_attempts,
            },
        },
        shutdown,
    );
    Ok(())
}

/// Resolves on SIGTERM (Kubernetes, `docker stop`) or Ctrl-C.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main]
async fn main() {
    // 1) Configuration. The logger does not exist yet, so a bad configuration
    //    is reported on stderr and the process ends: better than running with
    //    a dangerous default.
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(problems) => {
            for problem in problems {
                eprintln!("configuration error: {problem}");
            }
            std::process::exit(2);
        }
    };

    // 2) Logs, traces and metrics.
    let telemetry = Telemetry::init(&config);
    info!(
        environment = config.environment.as_str(),
        version = env!("CARGO_PKG_VERSION"),
        "Starting tcc-api"
    );
    for warning in &config.warnings {
        warn!(operation = "Loading configuration", "{}", warning);
    }

    // 3) Dependencies. Without them there is nothing to serve.
    let auth = match AuthState::new(
        &config.auth_domain,
        &config.auth_realm,
        &config.auth_audience,
    )
    .await
    {
        Ok(a) => a,
        Err(e) => {
            error!(operation = "Initialize AuthState", "Failed: {}", e);
            telemetry.shutdown();
            std::process::exit(1);
        }
    };

    let database = match Database::connect(
        &config.database_url,
        PoolSettings {
            max_connections: config.db_max_connections,
            acquire_timeout: config.db_acquire_timeout,
            statement_timeout: config.db_statement_timeout,
        },
    )
    .await
    {
        Ok(db) => db,
        Err(e) => {
            error!(operation = "Initialize Database", "Failed: {}", e);
            telemetry.shutdown();
            std::process::exit(1);
        }
    };
    telemetry::metrics::register_pool_gauges(database.pool.clone());

    application::team::configure_invitation_limit(config.invitations_per_address_per_hour);
    application::project::configure_project_limit(config.max_projects_per_user);

    let strict_limit = rate_limit::limit_config(
        config.rate_limit_sensitive_per_minute,
        Duration::from_secs(60),
        config.rate_limit_sensitive_burst,
        config.trusted_proxy_hops,
    );

    let app_state = AppState {
        auth,
        db: database,
        design_limits: DesignLimits::from_env(),
        shutting_down: Arc::new(AtomicBool::new(false)),
        strict_limit: strict_limit.clone(),
    };

    // 4) Background jobs and key refresh.
    let (stop_tx, stop_rx) = watch::channel(false);
    app_state
        .auth
        .spawn_refresh(config.jwks_refresh, stop_rx.clone());
    jobs::spawn_all(
        &config,
        app_state.db.clone(),
        app_state.design_limits.clone(),
        stop_rx,
    );

    // E-mail worker: sends what the request handlers queued in the outbox.
    if let Some(mail) = &config.mail {
        match start_mail_worker(mail, app_state.db.clone(), stop_tx.subscribe()) {
            Ok(()) => {}
            Err(e) => {
                error!(operation = "Start e-mail worker", "Failed: {}", e);
                telemetry.shutdown();
                std::process::exit(1);
            }
        }
    }

    // 5) Rate limiter: token bucket per client IP (see `rate_limit.rs` for how
    //    the client address is determined behind a proxy).
    let governor_conf = rate_limit::limit_config(
        config.rate_limit_per_second,
        Duration::from_secs(1),
        config.rate_limit_burst,
        config.trusted_proxy_hops,
    );
    // Old buckets of clients that went away are dropped regularly (otherwise
    // the map grows with every new address).
    {
        let limiter = governor_conf.limiter().clone();
        let strict = strict_limit.limiter().clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(60));
            loop {
                ticker.tick().await;
                limiter.retain_recent();
                strict.retain_recent();
            }
        });
    }

    // 6) Security response headers. They are set on EVERY response, including
    //    the ones of the layers below (429, 408, panics), because this layer
    //    sits outside of them.
    let mut security_headers = vec![
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        // API only: nothing to load, nothing to embed
        (
            "content-security-policy",
            "default-src 'none'; frame-ancestors 'none'",
        ),
        ("cross-origin-resource-policy", "same-site"),
        (
            "permissions-policy",
            "geolocation=(), camera=(), microphone=()",
        ),
        // API responses must not be cached by browsers or shared proxies.
        ("cache-control", "no-store"),
    ];
    if config.hsts {
        security_headers.push((
            "strict-transport-security",
            "max-age=63072000; includeSubDomains",
        ));
    }

    // 7) Middleware stack, outermost first:
    //    observe (request id, trace, metrics, access log)
    //      → security headers
    //      → CORS            (also answers preflights and decorates 429/408)
    //      → rate limiter
    //      → panic catcher   (a panic is a 500, not a dropped connection)
    //      → concurrency cap (shed load before the pool is exhausted)
    //      → timeout
    //      → routes (each with its own body-size limit)
    let cors_layer = CorsLayer::new()
        .allow_methods([
            Method::GET,
            Method::HEAD,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::DELETE,
        ])
        .allow_origin(config.allow_origins.clone())
        .allow_headers([
            AUTHORIZATION,
            CONTENT_TYPE,
            IF_MATCH,
            IF_NONE_MATCH,
            HeaderName::from_static(ACCESS_TOKEN_HEADER),
            HeaderName::from_static(PERSON_TOKEN_HEADER),
            HeaderName::from_static("traceparent"),
            HeaderName::from_static("tracestate"),
            HeaderName::from_static("uber-trace-id"),
            HeaderName::from_static(telemetry::http::REQUEST_ID_HEADER),
        ])
        // Cross-origin scripts may only read these response headers when they
        // are exposed: the ETag is needed for If-Match, Retry-After for 429.
        .expose_headers([
            ETAG,
            RETRY_AFTER,
            HeaderName::from_static(telemetry::http::REQUEST_ID_HEADER),
        ])
        .max_age(Duration::from_secs(600));

    let mut app = api::get_routes(app_state.clone())
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            config.request_timeout,
        ))
        .layer(tower::limit::GlobalConcurrencyLimitLayer::new(
            config.max_concurrent_requests,
        ))
        .layer(CatchPanicLayer::new())
        .layer(GovernorLayer::new(governor_conf).error_handler(rate_limit_response))
        .layer(cors_layer);
    for (name, value) in security_headers {
        app = app.layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        ));
    }
    let app = app
        .layer(from_fn(telemetry::http::observe))
        .with_state(app_state.clone());

    // 8) Serve until SIGTERM, then drain.
    let listener = tokio::net::TcpListener::bind(&config.addr)
        .await
        .unwrap_or_else(|e| {
            error!("Failed to bind to '{}': {}", config.addr, e);
            std::process::exit(1);
        });
    info!("Listening on {}", listener.local_addr().unwrap());

    let shutting_down = app_state.shutting_down.clone();
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        info!("Shutdown signal received, draining");
        shutting_down.store(true, Ordering::Relaxed);
        // Give the load balancer time to notice that readiness is down
        // before the listener stops accepting.
        tokio::time::sleep(Duration::from_secs(5)).await;
    });

    if let Err(e) = server.await {
        error!(error = %e, "Server error");
    }

    // 9) Stop jobs, close the pool, flush telemetry (the last requests).
    let _ = stop_tx.send(true);
    app_state.db.pool.close().await;
    info!("Server stopped");
    telemetry.shutdown();
}
