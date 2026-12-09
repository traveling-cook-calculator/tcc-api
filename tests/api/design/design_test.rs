use std::thread;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;
use crate::{
    auth::{get_user_1, get_user_2, get_user_no_permissions},
    create_project,
};

fn project_and_token() -> (Uuid, String) {
    let (token, _) = get_user_1();
    (create_project(), token)
}

fn header<'a>(res: &'a reqwest::blocking::Response, name: &str) -> &'a str {
    res.headers()
        .get(name)
        .unwrap_or_else(|| panic!("missing header {name}"))
        .to_str()
        .unwrap()
}

/// Creates the design from `body` in a fresh project of its own and returns
/// the status. Used by the table driven tests (the per-project write rate limit
/// applies to everything that is accepted).
fn status_of_create(body: &Value) -> StatusCode {
    let (project, token) = project_and_token();
    create_design(&project, &Uuid::new_v4(), &token, body).status()
}

// ---------------------------------------------------------------------------
// Happy path
// ---------------------------------------------------------------------------

#[test]
fn test_create_get_update_delete() {
    let (project, token) = project_and_token();
    let design = sample_design();
    let id = Uuid::new_v4();

    // like every create: 200 with an empty body
    let res = create_design(&project, &id, &token, &design);
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text().unwrap(), "");

    // list: summary fields only, no design content
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert_eq!(list["active"], Value::Null);
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    let entry = &list["data"][0];
    assert_eq!(entry["id"], json!(id));
    assert_eq!(entry["name"], "Classic timeline");
    assert_eq!(entry["ratio"], 1.25);
    assert_eq!(entry["revision"], 1);
    assert!(entry["updated_at"].is_string());
    assert!(entry["approx_bytes"].as_i64().unwrap() > 100);
    assert!(entry.get("elements").is_none());

    // get returns exactly what was written
    let res = get_design(&project, &id, &token);
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(header(&res, "etag"), "\"1\"");
    let got: Value = res.json().unwrap();
    assert_eq!(got, design);

    // update with the right If-Match: 200, empty body, new ETag
    let mut changed = design.clone();
    changed["name"] = json!("Renamed");
    let res = patch_design(&project, &id, &token, Some("\"1\""), &changed);
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(header(&res, "etag"), "\"2\"");
    assert_eq!(res.text().unwrap(), "");
    let got: Value = get_design(&project, &id, &token).json().unwrap();
    assert_eq!(got["name"], "Renamed");

    // delete: 200, then it is gone
    assert_eq!(
        delete_design(&project, &id, &token).status(),
        StatusCode::OK
    );
    assert_eq!(
        get_design(&project, &id, &token).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete_design(&project, &id, &token).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_create_with_an_existing_id_is_409() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());
    let res = create_design(&project, &id, &token, &sample_design());
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert!(error_of(res).contains("already exists"));
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
}

#[test]
fn test_the_same_design_id_in_another_project_is_independent() {
    // No 409 and no hint that the id exists elsewhere.
    let (token, _) = get_user_1();
    let (project_a, project_b) = (create_project(), create_project());
    let id = create_design_ok(&project_a, &token, &sample_design());
    let res = create_design(&project_b, &id, &token, &sample_design());
    assert_eq!(res.status(), StatusCode::OK);
}

#[test]
fn test_response_headers_of_design_json() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());
    let res = get_design(&project, &id, &token);
    assert_eq!(
        header(&res, "content-type"),
        "application/json; charset=utf-8"
    );
    assert_eq!(header(&res, "x-content-type-options"), "nosniff");
    assert_eq!(header(&res, "cache-control"), "private, no-cache");
    let vary: Vec<String> = res
        .headers()
        .get_all("vary")
        .iter()
        .map(|v| v.to_str().unwrap().to_ascii_lowercase())
        .collect();
    let vary = vary.join(",");
    assert!(
        vary.contains("authorization") && vary.contains("x-access-token"),
        "{vary}"
    );
}

#[test]
fn test_if_none_match_gives_304() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());
    let res = request(Method::GET, &design_path(&project, &id), Some(&token))
        .header("if-none-match", "\"1\"")
        .send()
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_MODIFIED);
    let res = request(Method::GET, &design_path(&project, &id), Some(&token))
        .header("if-none-match", "\"7\"")
        .send()
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[test]
fn test_text_is_stored_verbatim_and_never_interpreted() {
    let (project, token) = project_and_token();
    let mut design = sample_design();
    let text = "<script>alert(1)</script> **fett** {#guests}{icon:phone}{/guests} \"quoted\" & ä😀";
    design["elements"][1]["kind"]["text"] = json!(text);
    let id = create_design_ok(&project, &token, &design);
    let res = get_design(&project, &id, &token);
    assert_eq!(
        header(&res, "content-type"),
        "application/json; charset=utf-8"
    );
    let got: Value = res.json().unwrap();
    assert_eq!(got["elements"][1]["kind"]["text"], json!(text));
}

#[test]
fn test_read_only_image_fields_are_accepted_on_input() {
    // A client may send back what it received.
    let (project, token) = project_and_token();
    let mut design = sample_design();
    design["images"][0]["content_type"] = json!("image/png");
    design["images"][0]["sha256"] = json!("whatever");
    let id = create_design_ok(&project, &token, &design);
    let got: Value = get_design(&project, &id, &token).json().unwrap();
    assert!(got["images"][0].get("sha256").is_none());
}

// ---------------------------------------------------------------------------
// If-Match / optimistic concurrency
// ---------------------------------------------------------------------------

#[test]
fn test_update_requires_if_match() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());

    let res = patch_design(&project, &id, &token, None, &sample_design());
    assert_eq!(res.status(), StatusCode::PRECONDITION_REQUIRED);
    assert!(error_of(res).contains("If-Match"));

    for bad in ["\"2\"", "\"0\"", "*", "W/\"1\"", "1", "garbage"] {
        let res = patch_design(&project, &id, &token, Some(bad), &sample_design());
        assert_eq!(res.status(), StatusCode::PRECONDITION_FAILED, "{bad}");
    }
    // nothing changed
    let res = get_design(&project, &id, &token);
    assert_eq!(header(&res, "etag"), "\"1\"");
}

#[test]
fn test_missing_if_match_is_refused_before_the_body_is_read() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());
    // an invalid body still gets 428: the precondition comes first
    let res = request(Method::PATCH, &design_path(&project, &id), Some(&token))
        .header("content-type", "application/json")
        .body("{")
        .send()
        .unwrap();
    assert_eq!(res.status(), StatusCode::PRECONDITION_REQUIRED);
}

#[test]
fn test_stale_if_match_after_update_is_412() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());
    assert_eq!(
        patch_design(&project, &id, &token, Some("\"1\""), &sample_design()).status(),
        StatusCode::OK
    );
    // a second tab still holding revision 1
    assert_eq!(
        patch_design(&project, &id, &token, Some("\"1\""), &sample_design()).status(),
        StatusCode::PRECONDITION_FAILED
    );
}

#[test]
fn test_parallel_updates_exactly_one_wins() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());

    let handles: Vec<_> = (0..6)
        .map(|i| {
            let token = token.clone();
            thread::spawn(move || {
                let mut design = sample_design();
                design["name"] = json!(format!("writer {i}"));
                patch_design(&project, &id, &token, Some("\"1\""), &design).status()
            })
        })
        .collect();
    let statuses: Vec<StatusCode> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let ok = statuses.iter().filter(|s| **s == StatusCode::OK).count();
    let failed = statuses
        .iter()
        .filter(|s| **s == StatusCode::PRECONDITION_FAILED)
        .count();
    assert_eq!((ok, failed), (1, 5), "{statuses:?}");
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert_eq!(list["data"][0]["revision"], 2);
}

// ---------------------------------------------------------------------------
// Limits and validation (server side, exact)
// ---------------------------------------------------------------------------

fn text_element() -> Value {
    sample_design()["elements"][1].clone()
}

#[test]
fn test_design_count_limit() {
    let (project, token) = project_and_token();
    for _ in 0..8 {
        create_design_ok(&project, &token, &sample_design());
    }
    let res = create_design(&project, &Uuid::new_v4(), &token, &sample_design());
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(error_of(res).contains("Design limit reached"));
    // deleting one makes room again
    let list: Value = list_designs(&project, &token).json().unwrap();
    let first: Uuid = list["data"][0]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        delete_design(&project, &first, &token).status(),
        StatusCode::OK
    );
    create_design_ok(&project, &token, &sample_design());
}

#[test]
fn test_element_count_limit() {
    let make = |n: usize| {
        let mut design = sample_design();
        design["elements"] = json!(
            (0..n)
                .map(|_| {
                    let mut e = text_element();
                    e["id"] = json!(Uuid::new_v4().to_string());
                    e
                })
                .collect::<Vec<_>>()
        );
        design
    };
    assert_eq!(status_of_create(&make(60)), StatusCode::OK);
    assert_eq!(
        status_of_create(&make(61)),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[test]
fn test_every_numeric_and_text_limit_exactly() {
    // (pointer, value that must be accepted, value that must be rejected)
    let cases: Vec<(&str, Value, Value)> = vec![
        ("/ratio", json!(0.3), json!(0.29)),
        ("/ratio", json!(3.0), json!(3.01)),
        ("/elements/0/x", json!(-100.0), json!(-100.5)),
        ("/elements/0/y", json!(200.0), json!(200.5)),
        ("/elements/0/w", json!(0.1), json!(0.05)),
        ("/elements/0/h", json!(300.0), json!(300.5)),
        ("/elements/0/rotation", json!(360.0), json!(361.0)),
        ("/elements/0/opacity", json!(0.0), json!(-0.1)),
        ("/elements/0/kind/radius", json!(50.0), json!(50.5)),
        ("/elements/1/kind/size", json!(0.5), json!(0.4)),
        ("/elements/1/kind/line_height", json!(3.0), json!(3.1)),
        (
            "/elements/1/kind/letter_spacing",
            json!(-10.0),
            json!(-10.5),
        ),
        ("/elements/1/kind/block_gap", json!(5.0), json!(5.1)),
        ("/elements/2/kind/radius", json!(50.0), json!(51.0)),
        ("/elements/2/kind/border_width", json!(20.0), json!(21.0)),
        ("/name", json!("a".repeat(60)), json!("a".repeat(61))),
        (
            "/elements/0/name",
            json!("a".repeat(60)),
            json!("a".repeat(61)),
        ),
        (
            "/images/0/name",
            json!("a".repeat(60)),
            json!("a".repeat(61)),
        ),
        (
            "/elements/1/kind/text",
            json!("a".repeat(2000)),
            json!("a".repeat(2001)),
        ),
    ];
    for (ptr, ok, bad) in cases {
        let mut design = sample_design();
        *design.pointer_mut(ptr).unwrap() = ok.clone();
        assert_eq!(status_of_create(&design), StatusCode::OK, "{ptr}={ok}");

        let mut design = sample_design();
        *design.pointer_mut(ptr).unwrap() = bad.clone();
        assert_eq!(
            status_of_create(&design),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{ptr}={bad}"
        );
    }
}

#[test]
fn test_invalid_documents_are_rejected_with_422() {
    let (project, token) = project_and_token();
    let mut cases: Vec<(&str, Value)> = Vec::new();

    let mut d = sample_design();
    d["version"] = json!(2);
    cases.push(("wrong version", d));
    let mut d = sample_design();
    d["version"] = json!(0);
    cases.push(("version 0", d));
    let mut d = sample_design();
    d["unknown"] = json!(true);
    cases.push(("unknown top-level field", d));
    let mut d = sample_design();
    d["elements"][0]["unknown"] = json!(1);
    cases.push(("unknown element field", d));
    let mut d = sample_design();
    d["elements"][2]["kind"] = json!({"type": "list", "items": []});
    cases.push(("legacy list kind", d));
    let mut d = sample_design();
    d["elements"][1]["kind"]["font"] = json!("comic_sans");
    cases.push(("unknown font", d));
    let mut d = sample_design();
    d["elements"][1]["kind"]["missing"] = json!({"text": "x".repeat(41)});
    cases.push(("missing text too long", d));
    let mut d = sample_design();
    d["elements"][2]["show_if"] = json!("Not Valid");
    cases.push(("bad show_if", d));
    let mut d = sample_design();
    d["images"][0]["source"]["key"] = json!("../../etc/passwd");
    cases.push(("builtin key outside allowlist", d));
    let mut d = sample_design();
    d["background_image"] = json!(Uuid::new_v4());
    cases.push(("background image without entry", d));
    let mut d = sample_design();
    d["elements"][0]["kind"]["image"] = json!(Uuid::new_v4());
    cases.push(("element image without entry", d));
    let mut d = sample_design();
    d["elements"][1]["id"] = d["elements"][0]["id"].clone();
    cases.push(("duplicate element id", d));
    let mut d = sample_design();
    d["elements"][0]["id"] = json!("not-a-uuid");
    cases.push(("element id not a uuid", d));
    let mut d = sample_design();
    let first = d["images"][0].clone();
    d["images"].as_array_mut().unwrap().push(first);
    cases.push(("duplicate image id", d));
    let mut d = sample_design();
    d["name"] = json!("");
    cases.push(("empty design name", d));
    let mut d = sample_design();
    d["images"].as_array_mut().unwrap().push(json!({
        "id": Uuid::new_v4(), "name": "x", "source": {"type": "url", "url": "http://evil.example/a.png"}
    }));
    cases.push(("image source by URL", d));
    let mut d = sample_design();
    d["images"].as_array_mut().unwrap().push(json!({
        "id": Uuid::new_v4(), "name": "x",
        "source": {"type": "builtin", "key": "pot"}, "data_url": "data:image/png;base64,AAAA"
    }));
    cases.push(("data_url is not accepted", d));

    for (name, design) in cases {
        let res = create_design(&project, &Uuid::new_v4(), &token, &design);
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{name}");
        // an error message must be JSON and must not echo client input
        let msg = error_of(res);
        assert!(
            !msg.contains("evil.example") && !msg.contains("passwd"),
            "{name}: {msg}"
        );
    }
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert!(
        list["data"].as_array().unwrap().is_empty(),
        "nothing must be stored"
    );
}

#[test]
fn test_more_than_12_uploads_in_one_design_is_422() {
    let mut design = sample_design();
    for _ in 0..13 {
        design["images"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": Uuid::new_v4(), "name": "u", "source": {"type": "upload"}}));
    }
    assert_eq!(status_of_create(&design), StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn test_broken_json_is_400() {
    let (project, token) = project_and_token();
    for body in [&b"{"[..], b"", b"{\"version\":1} trailing", b"\xff\xfe\xfd"] {
        let res = create_design_raw(
            &project,
            &Uuid::new_v4(),
            &token,
            body.to_vec(),
            "application/json",
        );
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{body:?}");
        assert!(res.json::<Value>().unwrap()["error"].is_string());
    }
    // valid JSON of the wrong shape
    for body in [&b"null"[..], b"[1,2]", b"\"x\""] {
        let res = create_design_raw(
            &project,
            &Uuid::new_v4(),
            &token,
            body.to_vec(),
            "application/json",
        );
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body:?}");
    }
}

#[test]
fn test_numbers_that_are_not_finite() {
    let (project, token) = project_and_token();
    let template = sample_design().to_string();
    for literal in ["1e999", "-1e999", "NaN", "Infinity", "-Infinity", "1E400"] {
        let body = template.replacen("\"ratio\":1.25", &format!("\"ratio\":{literal}"), 1);
        assert!(body.contains(literal));
        let res = create_design_raw(
            &project,
            &Uuid::new_v4(),
            &token,
            body.into_bytes(),
            "application/json",
        );
        assert!(
            res.status() == StatusCode::BAD_REQUEST
                || res.status() == StatusCode::UNPROCESSABLE_ENTITY,
            "{literal} -> {}",
            res.status()
        );
    }
    // numbers as strings are not numbers
    let mut design = sample_design();
    design["ratio"] = json!("1.25");
    assert_eq!(
        create_design(&project, &Uuid::new_v4(), &token, &design).status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[test]
fn test_duplicate_keys_are_rejected() {
    let (project, token) = project_and_token();
    let template = sample_design().to_string();
    // top level
    let body = template.replacen("\"version\":1", "\"version\":1,\"version\":1", 1);
    let res = create_design_raw(
        &project,
        &Uuid::new_v4(),
        &token,
        body.into_bytes(),
        "application/json",
    );
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // nested: a second "fit" in an image element
    let body = template.replacen(
        "\"fit\":\"contain\"",
        "\"fit\":\"contain\",\"fit\":\"cover\"",
        1,
    );
    assert!(body.contains("\"fit\":\"cover\""));
    let res = create_design_raw(
        &project,
        &Uuid::new_v4(),
        &token,
        body.into_bytes(),
        "application/json",
    );
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn test_deeply_nested_json_is_rejected() {
    let (project, token) = project_and_token();
    let mut body = sample_design();
    let mut nested = json!(1);
    for _ in 0..60 {
        nested = json!([nested]);
    }
    body["extra"] = nested;
    let res = create_design(&project, &Uuid::new_v4(), &token, &body);
    assert!(res.status().is_client_error(), "{}", res.status());
}

#[test]
fn test_hostile_text_is_rejected() {
    let (project, token) = project_and_token();
    for bad in ["a\u{0}b", "a\u{202E}b", "a\u{2066}b", "a\u{7}b", "a\tb"] {
        for ptr in [
            "/elements/1/kind/text",
            "/name",
            "/elements/0/name",
            "/images/0/name",
        ] {
            let mut design = sample_design();
            *design.pointer_mut(ptr).unwrap() = json!(bad);
            let res = create_design(&project, &Uuid::new_v4(), &token, &design);
            assert_eq!(
                res.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{ptr} {bad:?}"
            );
        }
    }
    // a NUL byte as it arrives on the wire (JSON escape)
    let body = sample_design()
        .to_string()
        .replacen("Title", "Ti\\u0000tle", 1);
    let res = create_design_raw(
        &project,
        &Uuid::new_v4(),
        &token,
        body.into_bytes(),
        "application/json",
    );
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // newline is allowed in the text only
    let mut design = sample_design();
    design["name"] = json!("a\nb");
    assert_eq!(
        create_design(&project, &Uuid::new_v4(), &token, &design).status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[test]
fn test_css_injection_through_colors_is_rejected() {
    let (project, token) = project_and_token();
    let bad_colors = [
        "url(http://evil.example/x)",
        "red",
        "#ff00zz",
        "#fff;background:url(x)",
        "#fff}body{display:none",
        "#fff/*c*/",
        "#fff\n",
        "rgb(0,0,0);x:y",
        "var(--x)",
        "calc(1px+2px)",
        "expression(alert(1))",
        "rgba(0,0,0,2)",
        "rgb(300,0,0)",
        "{}",
        "",
    ];
    let places = [
        "/background_color",
        "/elements/1/kind/color",
        "/elements/2/kind/fill",
        "/elements/2/kind/border_color",
    ];
    for color in bad_colors {
        for ptr in places {
            let mut design = sample_design();
            *design.pointer_mut(ptr).unwrap() = json!(color);
            let res = create_design(&project, &Uuid::new_v4(), &token, &design);
            assert_eq!(
                res.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{ptr} {color:?}"
            );
        }
    }
    for color in [
        "#fff",
        "#ffff",
        "#ffffff",
        "#ffffffaa",
        "rgb(1, 2, 3)",
        "rgba(1, 2, 3, 0.5)",
        "transparent",
    ] {
        let mut design = sample_design();
        design["background_color"] = json!(color);
        let id = create_design_ok(&project, &token, &design);
        delete_design(&project, &id, &token);
    }
}

#[test]
fn test_body_size_limit_is_256_kib() {
    let (project, token) = project_and_token();
    let json = sample_design().to_string();
    let limit = 256 * 1024;

    // exactly at the limit (trailing whitespace is valid JSON) is fine
    let mut body = json.clone().into_bytes();
    body.resize(limit, b' ');
    let res = create_design_raw(&project, &Uuid::new_v4(), &token, body, "application/json");
    assert_eq!(res.status(), StatusCode::OK);

    // one byte more is 413 with a JSON error
    let mut body = json.clone().into_bytes();
    body.resize(limit + 1, b' ');
    let res = create_design_raw(&project, &Uuid::new_v4(), &token, body, "application/json");
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(res.json::<Value>().unwrap()["error"].is_string());

    // also when the length is not announced (chunked)
    let mut body = json.into_bytes();
    body.resize(limit + 1, b' ');
    let res = request(
        Method::POST,
        &design_path(&project, &Uuid::new_v4()),
        Some(&token),
    )
    .header("content-type", "application/json")
    .body(reqwest::blocking::Body::new(std::io::Cursor::new(body)))
    .send()
    .unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // far too large
    let res = create_design_raw(
        &project,
        &Uuid::new_v4(),
        &token,
        vec![b' '; 3 * 1024 * 1024],
        "application/json",
    );
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[test]
fn test_wrong_content_type_is_415() {
    let (project, token) = project_and_token();
    for ct in [
        "text/plain",
        "application/x-www-form-urlencoded",
        "application/json; charset=latin1",
    ] {
        let res = create_design_raw(
            &project,
            &Uuid::new_v4(),
            &token,
            sample_design().to_string().into_bytes(),
            ct,
        );
        assert_eq!(res.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE, "{ct}");
    }
}

// ---------------------------------------------------------------------------
// Active design
// ---------------------------------------------------------------------------

#[test]
fn test_set_and_clear_active_design() {
    let (project, token) = project_and_token();
    let a = create_design_ok(&project, &token, &sample_design());
    let b = create_design_ok(&project, &token, &sample_design());

    activate(&project, &a, &token);
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert_eq!(list["active"], json!(a));

    // switching leaves exactly one active design
    activate(&project, &b, &token);
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert_eq!(list["active"], json!(b));

    // deleting the active design makes active null
    assert_eq!(delete_design(&project, &b, &token).status(), StatusCode::OK);
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert_eq!(list["active"], Value::Null);

    activate(&project, &a, &token);
    let res = set_active(&project, &token, &json!({ "design_id": null }));
    assert_eq!(res.status(), StatusCode::OK);
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert_eq!(list["active"], Value::Null);
}

#[test]
fn test_set_active_validation() {
    let (project, token) = project_and_token();
    let a = create_design_ok(&project, &token, &sample_design());
    activate(&project, &a, &token);

    // unknown design
    let res = set_active(&project, &token, &json!({ "design_id": Uuid::new_v4() }));
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    // missing key, extra key, wrong type: refused like every malformed body
    for body in [
        json!({}),
        json!({"design_id": a, "x": 1}),
        json!({"design_id": 5}),
        json!([]),
    ] {
        let res = set_active(&project, &token, &body);
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    // a failed request does not change the active design
    let list: Value = list_designs(&project, &token).json().unwrap();
    assert_eq!(list["active"], json!(a));
}

// ---------------------------------------------------------------------------
// Authorization (IDOR)
// ---------------------------------------------------------------------------

#[test]
fn test_requires_authentication() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());
    let image = Uuid::new_v4();
    let paths = [
        (Method::GET, designs_path(&project)),
        (Method::POST, design_path(&project, &Uuid::new_v4())),
        (Method::GET, design_path(&project, &id)),
        (Method::PATCH, design_path(&project, &id)),
        (Method::DELETE, design_path(&project, &id)),
        (Method::PATCH, active_design_path(&project)),
        (Method::POST, image_path(&project, &image)),
        (Method::GET, image_path(&project, &image)),
        (Method::DELETE, image_path(&project, &image)),
    ];
    for (method, path) in paths {
        let res = request(method.clone(), &path, None).send().unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
        let res = request(method.clone(), &path, Some("not.a.jwt"))
            .send()
            .unwrap();
        assert_eq!(
            res.status(),
            StatusCode::UNAUTHORIZED,
            "{method} {path} garbage"
        );
    }
}

#[test]
fn test_user_without_role_is_forbidden() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());
    let (other, _) = get_user_no_permissions();
    for (method, path) in [
        (Method::GET, designs_path(&project)),
        (Method::GET, design_path(&project, &id)),
        (Method::POST, design_path(&project, &Uuid::new_v4())),
    ] {
        let res = request(method.clone(), &path, Some(&other)).send().unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{method} {path}");
    }
}

#[test]
fn test_foreign_project_is_not_found_for_every_endpoint() {
    let (project, token) = project_and_token();
    let id = create_design_ok(&project, &token, &sample_design());
    let image = Uuid::new_v4();
    upload_ok(&project, &image, &token, png(8, 8));

    let (stranger, _) = get_user_2();
    let body = sample_design();

    assert_eq!(
        list_designs(&project, &stranger).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        create_design(&project, &Uuid::new_v4(), &stranger, &body).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_design(&project, &id, &stranger).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        patch_design(&project, &id, &stranger, Some("\"1\""), &body).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete_design(&project, &id, &stranger).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        set_active(&project, &stranger, &json!({ "design_id": id })).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        upload(&project, &Uuid::new_v4(), &stranger, png(8, 8)).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_image(&project, &image, &stranger).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete_image(&project, &image, &stranger).status(),
        StatusCode::NOT_FOUND
    );

    // the same answer as for something that does not exist at all
    let missing_project = Uuid::new_v4();
    assert_eq!(
        list_designs(&project, &stranger).status(),
        list_designs(&missing_project, &stranger).status()
    );

    // and nothing was changed
    let got: Value = get_design(&project, &id, &token).json().unwrap();
    assert_eq!(got["name"], "Classic timeline");
}

#[test]
fn test_design_of_another_project_is_not_reachable_through_my_project() {
    // Both projects belong to the same owner: the path must still match.
    let (token, _) = get_user_1();
    let project_a = create_project();
    let project_b = create_project();
    let design_a = create_design_ok(&project_a, &token, &sample_design());

    assert_eq!(
        get_design(&project_b, &design_a, &token).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        patch_design(
            &project_b,
            &design_a,
            &token,
            Some("\"1\""),
            &sample_design()
        )
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete_design(&project_b, &design_a, &token).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        set_active(&project_b, &token, &json!({ "design_id": design_a })).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_design(&project_a, &design_a, &token).status(),
        StatusCode::OK
    );
}

// ---------------------------------------------------------------------------
// Rate limit (in the memory of the pod)
// ---------------------------------------------------------------------------

#[test]
fn test_write_rate_limit_per_project_returns_429_with_retry_after() {
    let (project, token) = project_and_token();
    // 30 writes per project in a burst, then one per 2 seconds (so a slow
    // machine gets a few more through while the loop is running)
    let mut accepted = 0;
    let mut limited = None;
    for _ in 0..300 {
        let res = set_active(&project, &token, &json!({ "design_id": null }));
        if res.status() == StatusCode::TOO_MANY_REQUESTS {
            limited = Some(res);
            break;
        }
        assert_eq!(res.status(), StatusCode::OK);
        accepted += 1;
    }
    let res = limited.expect("rate limit was never hit");
    assert!(accepted >= 30, "accepted {accepted}");
    let retry: u64 = header(&res, "retry-after").parse().unwrap();
    assert!((1..=5).contains(&retry), "Retry-After {retry}");
    assert!(res.json::<Value>().unwrap()["error"].is_string());

    // reads are not limited, and other projects are unaffected
    assert_eq!(list_designs(&project, &token).status(), StatusCode::OK);
    let other = create_project();
    assert_eq!(
        set_active(&other, &token, &json!({ "design_id": null })).status(),
        StatusCode::OK
    );
}
