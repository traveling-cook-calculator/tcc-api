use axum::{
    extract::{FromRequest, Request, rejection::JsonRejection},
    response::Json,
};
use serde::de::DeserializeOwned;
use tracing::debug;
use validator::Validate;

use crate::error::AppError;

/// A drop-in replacement for `axum::Json` that also runs the `validator` crate
/// after deserialisation. Any handler that previously accepted `Json<T>` for a
/// user-supplied payload should switch to `ValidatedJson<T>` — the type must
/// implement both `serde::Deserialize` and `validator::Validate`.
///
/// On failure the extractor returns the same `AppError` type used everywhere
/// else in the application, so error responses are consistent.
///
/// # Example
/// ```rust
/// async fn create_team(
///     ValidatedJson(payload): ValidatedJson<TeamCreateData>,
/// ) -> Result<(), AppError> { ... }
/// ```
pub struct ValidatedJson<T>(pub T);

impl<T, S> FromRequest<S> for ValidatedJson<T>
where
    T: DeserializeOwned + Validate,
    S: Send + Sync,
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        debug!("Validating JSON payload.");
        let Json(value) = Json::<T>::from_request(req, state)
            .await
            .map_err(AppError::from)?;

        value.validate().map_err(AppError::from)?;

        Ok(ValidatedJson(value))
    }
}

/// Formats `validator::ValidationErrors` into a human-readable, flat list
/// such as `"name: length must be between 1 and 200; mail: must be a valid email"`.
/// This is suitable for returning to API callers without leaking internals.
#[allow(dead_code)]
fn format_validation_errors(errors: &validator::ValidationErrors) -> String {
    errors
        .field_errors()
        .iter()
        .map(|(field, errs)| {
            let messages: Vec<String> = errs
                .iter()
                .map(|e| {
                    e.message
                        .as_ref()
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| e.code.to_string())
                })
                .collect();
            format!("{}: {}", field, messages.join(", "))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

// ---------------------------------------------------------------------------
// StrictValidatedJson
// ---------------------------------------------------------------------------

/// Like [`ValidatedJson`], for documents that are stored and shown to other
/// people (the schedule designs). On top of `serde` + `validator` it
///
/// * requires `Content-Type: application/json` (415 otherwise),
/// * rejects duplicate object keys and too deep nesting (`serde_json` would
///   silently take the last value of a duplicated key, so two parsers could
///   disagree about what a document means),
/// * answers broken JSON with 400, and everything else that is wrong with a
///   well-formed document (unknown fields, wrong types, rule violations) with
///   422.
///
/// Error messages name the field and the rule, never the offending value.
pub struct StrictValidatedJson<T>(pub T);

impl<T, S> FromRequest<S> for StrictValidatedJson<T>
where
    T: DeserializeOwned + Validate,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        require_json_content_type(req.headers())?;
        let bytes = axum::body::Bytes::from_request(req, state)
            .await
            .map_err(|rejection| {
                if rejection.status() == axum::http::StatusCode::PAYLOAD_TOO_LARGE {
                    AppError::payload_too_large(0)
                } else {
                    AppError::bad_request("The request body could not be read")
                }
            })?;
        Ok(StrictValidatedJson(parse_strict(&bytes)?))
    }
}

/// Only `application/json` (UTF-8) is accepted.
pub fn require_json_content_type(headers: &axum::http::HeaderMap) -> Result<(), AppError> {
    let value = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut parts = value.split(';').map(str::trim);
    let media_type = parts.next().unwrap_or("");
    let charset_ok = parts.all(|p| match p.strip_prefix("charset=") {
        Some(cs) => cs.trim_matches('"') == "utf-8",
        None => true,
    });
    if media_type == "application/json" && charset_ok {
        Ok(())
    } else {
        Err(AppError::unsupported_media_type(
            "The Content-Type must be application/json",
        ))
    }
}

/// Parses and validates a JSON document strictly (see [`StrictValidatedJson`]).
pub fn parse_strict<T: DeserializeOwned + Validate>(bytes: &[u8]) -> Result<T, AppError> {
    check_json_structure(bytes)?;

    let value: T = serde_json::from_slice(bytes).map_err(|e| {
        if e.is_syntax() || e.is_eof() {
            AppError::bad_request("The request body is not valid JSON")
        } else {
            // serde error texts can echo client-controlled key names, so only
            // the position is reported.
            AppError::unprocessable(format!(
                "The document does not match the expected format (near line {}, column {})",
                e.line(),
                e.column()
            ))
        }
    })?;

    // Not `AppError::from(ValidationErrors)`: that logs the offending values.
    value
        .validate()
        .map_err(|errors| AppError::unprocessable(first_validation_message(&errors)))?;
    Ok(value)
}

const MAX_JSON_DEPTH: usize = 8;
const DUPLICATE_KEY: &str = "duplicate key";
const TOO_DEEP: &str = "nesting too deep";

/// Walks the document once and fails on duplicate keys and deep nesting.
struct Walk {
    depth: usize,
}

impl<'de> serde::de::DeserializeSeed<'de> for Walk {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        if self.depth > MAX_JSON_DEPTH {
            return Err(serde::de::Error::custom(TOO_DEEP));
        }
        deserializer.deserialize_any(WalkVisitor { depth: self.depth })
    }
}

struct WalkVisitor {
    depth: usize,
}

impl<'de> serde::de::Visitor<'de> for WalkVisitor {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_none<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq
            .next_element_seed(Walk {
                depth: self.depth + 1,
            })?
            .is_some()
        {}
        Ok(())
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut seen = std::collections::HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key) {
                return Err(serde::de::Error::custom(DUPLICATE_KEY));
            }
            map.next_value_seed(Walk {
                depth: self.depth + 1,
            })?;
        }
        Ok(())
    }
}

fn check_json_structure(bytes: &[u8]) -> Result<(), AppError> {
    use serde::de::DeserializeSeed;

    let mut de = serde_json::Deserializer::from_slice(bytes);
    if let Err(e) = (Walk { depth: 1 }).deserialize(&mut de) {
        let msg = e.to_string();
        return Err(if msg.starts_with(DUPLICATE_KEY) {
            AppError::unprocessable("The JSON document contains a duplicate key")
        } else if msg.starts_with(TOO_DEEP) {
            AppError::bad_request("The JSON document is nested too deeply")
        } else {
            AppError::bad_request("The request body is not valid JSON")
        });
    }
    if de.end().is_err() {
        return Err(AppError::bad_request("The request body is not valid JSON"));
    }
    Ok(())
}

/// The first violation (sorted by path, so the answer is stable) as
/// `path: message`. Only the messages of the rules are used, never values.
pub fn first_validation_message(errors: &validator::ValidationErrors) -> String {
    let mut found = Vec::new();
    collect_messages(errors, String::new(), &mut found);
    found.sort();
    found
        .into_iter()
        .next()
        .map(|(path, message)| {
            if path.is_empty() {
                message
            } else {
                format!("{path}: {message}")
            }
        })
        .unwrap_or_else(|| "The document violates a rule".to_string())
}

fn collect_messages(
    errors: &validator::ValidationErrors,
    prefix: String,
    out: &mut Vec<(String, String)>,
) {
    use validator::ValidationErrorsKind;

    for (field, kind) in errors.errors() {
        // Schema level rules are reported with their own path in the message.
        let path = if *field == "__all__" {
            prefix.clone()
        } else if prefix.is_empty() {
            field.to_string()
        } else {
            format!("{prefix}.{field}")
        };
        match kind {
            ValidationErrorsKind::Field(list) => {
                for e in list {
                    let message = e
                        .message
                        .as_ref()
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| e.code.to_string());
                    out.push((path.clone(), message));
                }
            }
            ValidationErrorsKind::Struct(inner) => collect_messages(inner, path, out),
            ValidationErrorsKind::List(items) => {
                for (index, inner) in items {
                    collect_messages(inner, format!("{path}[{index}]"), out);
                }
            }
        }
    }
}
