//! Contract test: every operation that the OpenAPI document declares as
//! "bearer token only" must refuse a request without a token (401).
//!
//! The router attaches the auth middleware per route, so a new route that
//! forgets it would silently be public. This test makes that visible, as long
//! as the new route is documented (which the project requires anyway).
//!
//! Operations with their own `security:` list are skipped: `security: []` is
//! public on purpose (health), and the ones that accept the team token are
//! authorised inside the handler.

use std::collections::BTreeSet;

use reqwest::{Method, StatusCode};
use uuid::Uuid;

use crate::get_client;

const SPEC: &str = include_str!("../../../openapi/swagger.yml");

/// (path template, method) of all operations without an own `security:`.
fn bearer_only_operations() -> BTreeSet<(String, String)> {
    let mut result = BTreeSet::new();
    let mut in_paths = false;
    let mut path: Option<String> = None;
    let mut op: Option<(String, bool)> = None; // (method, has own security)

    let mut flush = |path: &Option<String>, op: &mut Option<(String, bool)>| match (path, op.take())
    {
        (Some(p), Some((m, false))) => {
            result.insert((p.clone(), m));
        }
        _ => {}
    };

    for line in SPEC.lines() {
        if line.starts_with("paths:") {
            in_paths = true;
            continue;
        }
        if in_paths && !line.starts_with(' ') && !line.is_empty() {
            // next top-level key (components:)
            flush(&path, &mut op);
            break;
        }
        if !in_paths {
            continue;
        }
        if line.starts_with("  /") && line.trim_end().ends_with(':') {
            flush(&path, &mut op);
            path = Some(line.trim().trim_end_matches(':').to_string());
            continue;
        }
        // an operation starts with exactly four spaces: `    get:`
        let at_operation_level = line.starts_with("    ") && !line.starts_with("     ");
        if at_operation_level {
            for method in ["get", "post", "patch", "put", "delete"] {
                if line.trim() == format!("{method}:") {
                    flush(&path, &mut op);
                    op = Some((method.to_string(), false));
                }
            }
        }
        if let Some((_, own)) = op.as_mut().filter(|_| line.starts_with("      security:")) {
            *own = true;
        }
    }
    flush(&path, &mut op);
    result
}

fn fill(path: &str) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let end = rest[start..].find('}').unwrap() + start;
        out.push_str(&Uuid::new_v4().to_string());
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

#[test]
fn the_inventory_is_not_empty() {
    // protects the parser: if the document layout changes and nothing is found,
    // the real test below would pass for the wrong reason
    let ops = bearer_only_operations();
    assert!(ops.len() >= 20, "only {} operations found", ops.len());
    assert!(ops.contains(&("/project".to_string(), "get".to_string())));
}

#[test]
fn bearer_only_operations_reject_requests_without_a_token() {
    let (client, base_url) = get_client();
    let mut failures = Vec::new();
    for (path, method) in bearer_only_operations() {
        let method = Method::from_bytes(method.to_uppercase().as_bytes()).unwrap();
        let url = format!("{}{}", base_url, fill(&path));
        let res = client
            .request(method.clone(), &url)
            .header("x-forwarded-for", "127.0.0.1")
            .send()
            .expect("Failed to send request");
        if res.status() != StatusCode::UNAUTHORIZED {
            failures.push(format!("{method} {path} -> {}", res.status()));
        }
    }
    assert!(
        failures.is_empty(),
        "operations that are documented as bearer-only but answered without a token:\n{}",
        failures.join("\n")
    );
}

#[test]
fn a_garbage_token_is_rejected_everywhere_it_is_evaluated() {
    let (client, base_url) = get_client();
    for (path, method) in bearer_only_operations().into_iter().take(10) {
        let method = Method::from_bytes(method.to_uppercase().as_bytes()).unwrap();
        let res = client
            .request(method, format!("{}{}", base_url, fill(&path)))
            .header("authorization", "Bearer not.a.jwt")
            .header("x-forwarded-for", "127.0.0.1")
            .send()
            .expect("Failed to send request");
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
}
