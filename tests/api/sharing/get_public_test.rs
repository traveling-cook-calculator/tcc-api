use reqwest::StatusCode;
use uuid::Uuid;

use crate::{create_project, get_client, sharing::setup};

fn execute_get_public(project_id: &Uuid) -> reqwest::blocking::Response {
    let (client, base_url) = get_client();
    // Deliberately no `authorization` header: this is the share link page.
    client
        .get(format!(
            "{}/project/{}/share_team_config/public",
            base_url, project_id
        ))
        .header("x-forwarded-for", "127.0.0.1")
        .send()
        .expect("Failed to send request")
}

#[test]
fn test_get_public_share_config_without_auth() {
    let project_id = setup();

    let res = execute_get_public(&project_id);
    assert_eq!(res.status(), StatusCode::OK, "Response: {:#?}", res);
    let json: serde_json::Value = res.json().expect("Failed to parse JSON");

    assert!(json["project_name"].is_string());
    assert!(json["invite_text"].is_string());
    assert_eq!(json["require_email_verification"], true);
    assert_eq!(
        json["required_fields"],
        serde_json::json!(["mail", "phone", "members", "diets"])
    );
    assert_eq!(json["max_teams"], 5);
    assert_eq!(
        json["allowed_fields"],
        serde_json::json!(["mail", "phone", "members", "diets"])
    );
    // Facts the registration and team pages explain themselves with.
    assert_eq!(json["registration_full"], false);
    assert_eq!(json["plan_published"], false);
    // The participant pages need these two for their "in review" notices.
    assert!(json["default_needs_check"].is_boolean());
    assert!(json["review_trigger_fields"].is_array());
    assert!(json["created"].is_string());

    // How the organiser is notified must not leak to anonymous callers.
    for key in [
        "notify_admin_on_review",
        "notify_admin_on_create",
        "notify_admin_on_cancel",
    ] {
        assert!(json.get(key).is_none(), "'{key}' must not be public");
    }
}

#[test]
fn test_get_public_share_config_no_config() {
    let project_id = create_project();
    let res = execute_get_public(&project_id);
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);
}

#[test]
fn test_get_public_share_config_unknown_project() {
    let res = execute_get_public(&Uuid::new_v4());
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);
}

#[test]
fn test_private_share_config_still_requires_auth() {
    let project_id = setup();
    let (client, base_url) = get_client();
    let res = client
        .get(format!(
            "{}/project/{}/share_team_config",
            base_url, project_id
        ))
        .header("x-forwarded-for", "127.0.0.1")
        .send()
        .expect("Failed to send request");
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}
