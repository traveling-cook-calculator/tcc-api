//! One middleware for everything that is observed per HTTP request:
//!
//! * request id (`X-Request-Id`): taken from the caller if it looks sane,
//!   otherwise generated; returned in the response and attached to the span,
//!   so a user report ("request abc failed") leads to the trace and the logs,
//! * W3C trace context (`traceparent`): the span becomes a child of the
//!   caller's span, so the traces of the frontend and the API join,
//! * one span per request with the attributes of the OpenTelemetry HTTP
//!   semantic conventions,
//! * the metrics `http.server.request.duration` / `http.server.active_requests`,
//! * exactly one access-log event per request.
//!
//! It must be the outermost layer so that requests rejected by the rate
//! limiter, the timeout or the concurrency limit are visible as well.
//!
//! What is deliberately NOT recorded: query strings, headers (`Authorization`,
//! `X-Access-Token`), bodies and client IP addresses. IP addresses are personal
//! data; they stay in the access logs of the ingress, which has its own
//! (short) retention.

use std::time::Instant;

use axum::{
    extract::{MatchedPath, Request},
    http::{HeaderName, HeaderValue},
    middleware::Next,
    response::Response,
};
use opentelemetry::{KeyValue, global};
use opentelemetry_http::HeaderExtractor;
use tracing::{Instrument, Level, field::Empty};
use tracing_opentelemetry::OpenTelemetrySpanExt;
use uuid::Uuid;

use super::metrics::metrics;

pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// Accepts ids of at most 64 characters from `[A-Za-z0-9_-]`. Anything else
/// would let a caller inject arbitrary text into logs.
fn sane_request_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn request_id_of(req: &Request) -> String {
    req.headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|v| sane_request_id(v))
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string())
}

/// Health probes are polled every few seconds. They are traced and counted,
/// but their access log line is only written at debug level.
fn is_probe(route: &str) -> bool {
    route.starts_with("/health")
}

pub async fn observe(req: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = req.method().as_str().to_string();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "unmatched".to_string());
    let request_id = request_id_of(&req);

    let span = tracing::info_span!(
        "http.request",
        otel.name = %format!("{method} {route}"),
        otel.kind = "server",
        otel.status_code = Empty,
        http.request.method = %method,
        http.route = %route,
        http.response.status_code = Empty,
        request.id = %request_id,
    );
    let parent = global::get_text_map_propagator(|p| p.extract(&HeaderExtractor(req.headers())));
    let _ = span.set_parent(parent);

    let active_attrs = [KeyValue::new("http.request.method", method.clone())];
    metrics().http_active.add(1, &active_attrs);

    let mut response = next.run(req).instrument(span.clone()).await;

    metrics().http_active.add(-1, &active_attrs);

    let status = response.status();
    let elapsed = started.elapsed();
    span.record("http.response.status_code", status.as_u16());
    if status.is_server_error() {
        span.record("otel.status_code", "ERROR");
    }
    metrics().http_duration.record(
        elapsed.as_secs_f64(),
        &[
            KeyValue::new("http.request.method", method.clone()),
            KeyValue::new("http.route", route.clone()),
            KeyValue::new("http.response.status_code", i64::from(status.as_u16())),
        ],
    );

    let level = if status.is_server_error() {
        Level::ERROR
    } else if matches!(status.as_u16(), 401 | 403 | 429) {
        Level::WARN
    } else if is_probe(&route) {
        Level::DEBUG
    } else {
        Level::INFO
    };
    let duration_ms = elapsed.as_millis() as u64;
    // `event!` needs a constant level, hence the match.
    macro_rules! access_log {
        ($lvl:expr) => {
            tracing::event!(
                parent: &span,
                $lvl,
                event.name = "http.access",
                http.request.method = %method,
                http.route = %route,
                http.response.status_code = status.as_u16(),
                duration_ms,
                request.id = %request_id,
                "request finished"
            )
        };
    }
    match level {
        Level::ERROR => access_log!(Level::ERROR),
        Level::WARN => access_log!(Level::WARN),
        Level::DEBUG => access_log!(Level::DEBUG),
        _ => access_log!(Level::INFO),
    }

    if let Ok(value) = HeaderValue::from_str(&request_id) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_harmless_request_ids_are_accepted() {
        assert!(sane_request_id("3f2b9c1e-7a54-4d0e-9a55-0c1d2e3f4a5b"));
        assert!(sane_request_id("abc_DEF-123"));
        assert!(!sane_request_id(""));
        assert!(!sane_request_id(&"a".repeat(65)));
        assert!(!sane_request_id("evil\nINFO fake log line"));
        assert!(!sane_request_id("a b"));
    }

    #[test]
    fn probes_are_recognised() {
        assert!(is_probe("/health"));
        assert!(is_probe("/health/ready"));
        assert!(!is_probe("/project/{project_id}"));
    }
}
