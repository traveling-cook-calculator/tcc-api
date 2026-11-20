//! Regression guard: secrets must never end up in logs or traces.
//!
//! `#[tracing::instrument]` records every argument of a function as a span
//! field unless it is listed in `skip(...)`. Span fields are printed with every
//! log line inside the span and exported with the traces. A function that takes
//! a token (e.g. the secret team token) must therefore skip it. This test scans
//! the sources for exactly that mistake.

use std::{fs, path::Path};

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Names of the parameters in a signature that look like secrets. `extra` are
/// names that are only sensitive in the given context.
fn secret_params(signature: &str, extra: &[&str]) -> Vec<String> {
    let mut names = Vec::new();
    for part in signature.split([',', '(']) {
        if let Some((name, _)) = part.split_once(':') {
            // `Json(payload): Json<X>` is a pattern, the name is inside the parentheses
            let name = name
                .trim()
                .trim_start_matches("mut ")
                .trim()
                .trim_end_matches(')');
            let lower = name.to_ascii_lowercase();
            if !name.is_empty()
                && name.chars().all(|c| c.is_alphanumeric() || c == '_')
                && (lower.contains("token")
                    || lower.contains("password")
                    || lower.contains("secret")
                    || extra.contains(&lower.as_str()))
            {
                names.push(name.to_string());
            }
        }
    }
    names
}

#[test]
fn instrumented_functions_do_not_record_secrets() {
    let mut files = Vec::new();
    rust_files(Path::new("src"), &mut files);
    let mut problems = Vec::new();

    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        let mut rest = text.as_str();
        while let Some(pos) = rest.find("#[tracing::instrument(") {
            let after = &rest[pos..];
            let attr_end = after.find(")]").map(|i| i + 2).unwrap_or(after.len());
            let attr = &after[..attr_end];
            let tail = &after[attr_end..];
            let sig_end = tail.find('{').unwrap_or(tail.len());
            let signature = &tail[..sig_end];

            // Request bodies hold personal data (name, mail, phone, address,
            // dietary needs) or text that people typed, and the claims hold the
            // mail address of the user: none of them may be recorded in spans
            // (spans go to the trace backend). Applies to every file.
            let extra: &[&str] = &[
                "payload",
                "body",
                "claims",
                "dto",
                "data",
                "recipient_email",
                "recipient",
                "email",
                "mail",
                "phone",
                "diets",
                "address",
            ];

            if !attr.contains("skip_all") {
                for name in secret_params(signature, extra) {
                    let skipped = attr
                        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .any(|word| word == name);
                    if !skipped {
                        problems.push(format!(
                            "{}: parameter `{name}` is recorded",
                            file.display()
                        ));
                    }
                }
            }
            rest = &after[attr_end..];
        }
    }
    assert!(
        problems.is_empty(),
        "secrets in tracing spans:\n{}",
        problems.join("\n")
    );
}

#[test]
fn the_scan_detects_the_mistake() {
    assert_eq!(
        secret_params(
            "fn x(&self, id: &Uuid, access_token: &str, mut password: String) ",
            &[]
        ),
        vec!["access_token".to_string(), "password".to_string()]
    );
    assert!(secret_params("fn x(&self, id: &Uuid, name: &str) ", &[]).is_empty());
    assert_eq!(
        secret_params("fn x(payload: Json<X>, body: Bytes) ", &["payload", "body"]),
        vec!["payload".to_string(), "body".to_string()]
    );
    assert_eq!(
        secret_params("fn x(Json(payload): Json<X>) ", &["payload"]),
        vec!["payload".to_string()]
    );
}
