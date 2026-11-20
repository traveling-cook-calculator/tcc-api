//! Helpers for the design responses: `If-Match`/`ETag`, JSON responses with the
//! right cache headers and the headers of image responses.

use axum::{
    body::Body,
    extract::FromRequestParts,
    http::{
        HeaderMap, HeaderName, HeaderValue, StatusCode,
        header::{
            CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG,
            IF_MATCH, IF_NONE_MATCH, VARY,
        },
        request::Parts,
    },
    response::{IntoResponse, Response},
};
use serde::Serialize;

use crate::{api::auth::ACCESS_TOKEN_HEADER, domain::design::DesignImageData, error::AppError};

const NOSNIFF: HeaderName = HeaderName::from_static("x-content-type-options");
const CORP: HeaderName = HeaderName::from_static("cross-origin-resource-policy");

pub fn etag_for_revision(revision: i64) -> String {
    format!("\"{revision}\"")
}

/// The revision from the mandatory `If-Match` header of a replace request.
/// Extracted before the body is read: without the header the request is
/// refused (428) without parsing anything. Only the strong ETag `"<revision>"`
/// can match; `*`, weak or malformed values never do (412).
pub struct IfMatch(pub i64);

impl<S: Send + Sync> FromRequestParts<S> for IfMatch {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parse_if_match(&parts.headers).map(IfMatch)
    }
}

pub fn parse_if_match(headers: &HeaderMap) -> Result<i64, AppError> {
    let raw = headers
        .get(IF_MATCH)
        .ok_or_else(AppError::precondition_required)?
        .to_str()
        .map_err(|_| AppError::precondition_failed())?
        .trim();
    raw.strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .and_then(|r| r.parse::<i64>().ok())
        .filter(|rev| *rev >= 1)
        .ok_or_else(AppError::precondition_failed)
}

/// Does `If-None-Match` contain the current ETag?
pub fn if_none_match_hit(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get(IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| {
            raw.split(',')
                .map(|t| t.trim().trim_start_matches("W/"))
                .any(|t| t == etag || t == "*")
        })
}

/// Token header of a participant, if present and readable.
pub fn access_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(ACCESS_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
}

fn common_headers(headers: &mut HeaderMap) {
    headers.insert(NOSNIFF, HeaderValue::from_static("nosniff"));
    // The responses depend on who asks.
    headers.append(
        VARY,
        HeaderValue::from_static("Authorization, X-Access-Token"),
    );
}

/// JSON that readers revalidate with the ETag; shared caches must not store it.
pub fn json_response<T: Serialize>(value: &T, etag: &str) -> Result<Response, AppError> {
    let body = serde_json::to_vec(value).map_err(AppError::from)?;
    let mut response = (StatusCode::OK, Body::from(body)).into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    common_headers(headers);
    headers.insert(
        ETAG,
        HeaderValue::from_str(etag).map_err(|e| AppError::internal_error(e.into()))?,
    );
    Ok(response)
}

pub fn not_modified(etag: &str) -> Result<Response, AppError> {
    let mut response = StatusCode::NOT_MODIFIED.into_response();
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    common_headers(headers);
    headers.insert(
        ETAG,
        HeaderValue::from_str(etag).map_err(|e| AppError::internal_error(e.into()))?,
    );
    Ok(response)
}

/// An image as the server re-encoded it. Content type, disposition and
/// policies are decided here, never taken from the upload; the file name is
/// never part of the response.
pub fn image_response(image: DesignImageData) -> Result<Response, AppError> {
    let content_type = match image.content_type.as_str() {
        "image/png" => HeaderValue::from_static("image/png"),
        "image/jpeg" => HeaderValue::from_static("image/jpeg"),
        _ => {
            return Err(AppError::internal_error(anyhow::anyhow!(
                "stored image has an unexpected content type"
            )));
        }
    };
    let etag = format!("\"{}\"", image.sha256);

    let mut response = (StatusCode::OK, Body::from(image.data)).into_response();
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, content_type);
    headers.insert(CONTENT_DISPOSITION, HeaderValue::from_static("inline"));
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    headers.insert(CORP, HeaderValue::from_static("same-site"));
    common_headers(headers);
    headers.insert(
        ETAG,
        HeaderValue::from_str(&etag).map_err(|e| AppError::internal_error(e.into()))?,
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(HeaderName::from_static(k), HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn if_match_parsing() {
        assert!(matches!(
            parse_if_match(&headers(&[])),
            Err(AppError::PreconditionRequired)
        ));
        assert_eq!(
            parse_if_match(&headers(&[("if-match", "\"7\"")])).unwrap(),
            7
        );
        for bad in [
            "*",
            "W/\"7\"",
            "7",
            "\"abc\"",
            "\"0\"",
            "\"-1\"",
            "\"\"",
            "\"7\", \"8\"",
        ] {
            assert!(
                matches!(
                    parse_if_match(&headers(&[("if-match", bad)])),
                    Err(AppError::PreconditionFailed)
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn if_none_match() {
        let h = headers(&[("if-none-match", "\"a\", W/\"b\"")]);
        assert!(if_none_match_hit(&h, "\"a\""));
        assert!(if_none_match_hit(&h, "\"b\""));
        assert!(!if_none_match_hit(&h, "\"c\""));
        assert!(!if_none_match_hit(&headers(&[]), "\"a\""));
    }

    #[test]
    fn image_response_headers() {
        let res = image_response(DesignImageData {
            content_type: "image/png".into(),
            data: vec![1, 2, 3],
            sha256: "ab".repeat(32),
        })
        .unwrap();
        let h = res.headers();
        assert_eq!(h[CONTENT_TYPE], "image/png");
        assert_eq!(h["x-content-type-options"], "nosniff");
        assert_eq!(h[CONTENT_SECURITY_POLICY], "default-src 'none'; sandbox");
        assert_eq!(h[CONTENT_DISPOSITION], "inline");
        assert_eq!(h[CACHE_CONTROL], "private, max-age=31536000, immutable");
        assert!(
            h.get_all(VARY)
                .iter()
                .any(|v| v.to_str().unwrap().contains("Authorization"))
        );
        assert!(
            image_response(DesignImageData {
                content_type: "image/svg+xml".into(),
                data: vec![],
                sha256: "ab".repeat(32),
            })
            .is_err()
        );
    }
}
