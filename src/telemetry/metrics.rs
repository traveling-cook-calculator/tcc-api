//! All metrics of the service in one place.
//!
//! Conventions (see `docs/OBSERVABILITY.md`):
//! * HTTP metrics follow the OpenTelemetry semantic conventions
//!   (`http.server.request.duration`, `http.server.active_requests`).
//! * Everything that is specific to this service starts with `tcc.`.
//! * Attribute values are always from a small fixed set (route templates,
//!   enum-like reasons). Never put ids, names, mail addresses or IPs into an
//!   attribute: that would explode the number of time series and would put
//!   personal data into the metrics backend.

use std::sync::OnceLock;

use opentelemetry::{
    KeyValue, global,
    metrics::{Counter, Gauge, Histogram, UpDownCounter},
};
use sqlx::PgPool;

pub struct Metrics {
    pub http_duration: Histogram<f64>,
    pub http_active: UpDownCounter<i64>,
    pub auth_failures: Counter<u64>,
    pub rate_limited: Counter<u64>,
    pub teams_created: Counter<u64>,
    pub privacy_requests: Counter<u64>,
    pub job_runs: Counter<u64>,
    pub job_duration: Histogram<f64>,
    pub retention_deleted: Counter<u64>,
    pub jwks_refresh: Counter<u64>,
    pub emails: Counter<u64>,
    pub email_queue: Gauge<u64>,
}

static METRICS: OnceLock<Metrics> = OnceLock::new();

/// The global instruments. They are created on first use from the global
/// meter provider (a no-op provider until `telemetry::init` has run).
pub fn metrics() -> &'static Metrics {
    METRICS.get_or_init(|| {
        let meter = global::meter("tcc-api");
        Metrics {
            http_duration: meter
                .f64_histogram("http.server.request.duration")
                .with_unit("s")
                .with_description("Duration of inbound HTTP requests")
                .with_boundaries(vec![
                    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
                ])
                .build(),
            http_active: meter
                .i64_up_down_counter("http.server.active_requests")
                .with_description("Requests that are currently being processed")
                .build(),
            auth_failures: meter
                .u64_counter("tcc.auth.failures")
                .with_description("Rejected authentication attempts by reason")
                .build(),
            rate_limited: meter
                .u64_counter("tcc.rate_limit.rejected")
                .with_description("Requests rejected by a rate limiter by scope")
                .build(),
            teams_created: meter
                .u64_counter("tcc.teams.created")
                .with_description("Teams created by actor (admin/participant)")
                .build(),
            privacy_requests: meter
                .u64_counter("tcc.privacy.requests")
                .with_description("Data subject requests (export, erase) by type")
                .build(),
            job_runs: meter
                .u64_counter("tcc.job.runs")
                .with_description("Runs of background jobs by job and outcome")
                .build(),
            job_duration: meter
                .f64_histogram("tcc.job.duration")
                .with_unit("s")
                .with_description("Duration of background job runs")
                .build(),
            retention_deleted: meter
                .u64_counter("tcc.retention.deleted")
                .with_description("Rows/objects deleted by the retention job by kind")
                .build(),
            emails: meter
                .u64_counter("tcc.email.processed")
                .with_description(
                    "Delivery attempts by mail type and outcome (sent/retry/failed/dropped)",
                )
                .build(),
            email_queue: meter
                .u64_gauge("tcc.email.queue.pending")
                .with_description("Mails waiting in the outbox")
                .build(),
            jwks_refresh: meter
                .u64_counter("tcc.jwks.refresh")
                .with_description("Refreshes of the signing keys of the auth server")
                .build(),
        }
    })
}

/// Reports the state of the connection pool (observable gauge, read at every
/// export, no polling task needed).
pub fn register_pool_gauges(pool: PgPool) {
    let meter = global::meter("tcc-api");
    let _ = meter
        .u64_observable_gauge("db.client.connections.usage")
        .with_description("Connections of the database pool by state")
        .with_callback({
            let pool = pool.clone();
            move |observer| {
                let size = pool.size();
                let idle = pool.num_idle() as u32;
                observer.observe(
                    u64::from(size.saturating_sub(idle)),
                    &[KeyValue::new("db.client.connections.state", "used")],
                );
                observer.observe(
                    u64::from(idle),
                    &[KeyValue::new("db.client.connections.state", "idle")],
                );
            }
        })
        .build();
    let _ = meter
        .u64_observable_gauge("db.client.connections.max")
        .with_description("Maximum size of the database pool")
        .with_callback(move |observer| {
            observer.observe(u64::from(pool.options().get_max_connections()), &[]);
        })
        .build();
}
