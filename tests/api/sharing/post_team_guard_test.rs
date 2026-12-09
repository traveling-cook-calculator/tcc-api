//! What a guest cannot do when registering through the share link: bots, the age condition, a
//! guessable secret, and values the form would never send.

use reqwest::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::post_team_test::execute_create;
use crate::{
    auth::get_user_1,
    create_project, get_client,
    sharing::post_test::{create_share_config_default, get_share_create_json},
    team::{assert_team_not_found, get_team, post_test::get_team_create_json},
};

/// A project that anybody can register for, without required fields.
fn open_project() -> Uuid {
    let project_id = create_project();
    let (admin_token, _) = get_user_1();
    create_share_config_default(
        &project_id,
        &admin_token,
        false,
        false,
        &vec![],
        &None,
        &None,
    );
    project_id
}

fn registration(access_token: &Uuid) -> serde_json::Value {
    get_team_create_json(
        None,
        true,
        true,
        true,
        true,
        true,
        true,
        access_token.to_string(),
    )
}

fn register(
    project_id: &Uuid,
    team_id: &Uuid,
    payload: serde_json::Value,
) -> reqwest::blocking::Response {
    execute_create(project_id, team_id, payload, None)
}

// ---------------------------------------------------------------------------
// Bots
// ---------------------------------------------------------------------------

#[test]
fn test_a_filled_honeypot_looks_like_a_success_but_creates_nothing() {
    let project_id = open_project();
    let team_id = Uuid::new_v4();
    let mut payload = registration(&Uuid::new_v4());
    payload["website"] = json!("https://spam.example");

    let res = register(&project_id, &team_id, payload);

    assert!(res.status().is_success(), "Response: {:#?}", res);
    assert_team_not_found(&project_id, &team_id);
}

#[test]
fn test_a_honeypot_of_only_spaces_is_an_empty_field() {
    let project_id = open_project();
    let team_id = Uuid::new_v4();
    let mut payload = registration(&Uuid::new_v4());
    payload["website"] = json!("   ");

    let res = register(&project_id, &team_id, payload);

    assert!(res.status().is_success(), "Response: {:#?}", res);
    assert_eq!(get_team(&project_id, &team_id)["name"], "TestTeam");
}

// ---------------------------------------------------------------------------
// The age condition
// ---------------------------------------------------------------------------

fn project_with_age_condition() -> Uuid {
    let project_id = create_project();
    let (admin_token, _) = get_user_1();
    let mut payload = get_share_create_json(
        false,
        false,
        &vec![],
        &None,
        &None,
        &None,
        &vec![],
        false,
        false,
        false,
    );
    payload["require_adult"] = json!(true);
    let (client, base_url) = get_client();
    let res = client
        .post(format!("{base_url}/project/{project_id}/share_team_config"))
        .header("authorization", format!("Bearer {admin_token}"))
        .header("x-forwarded-for", "127.0.0.1")
        .json(&payload)
        .send()
        .expect("Failed to send request");
    assert!(res.status().is_success(), "Response: {:#?}", res);
    project_id
}

#[test]
fn test_registration_needs_the_age_confirmation_when_the_event_asks_for_it() {
    let project_id = project_with_age_condition();

    for confirmation in [None, Some(false)] {
        let team_id = Uuid::new_v4();
        let mut payload = registration(&Uuid::new_v4());
        if let Some(value) = confirmation {
            payload["adult_confirmed"] = json!(value);
        }

        let res = register(&project_id, &team_id, payload);

        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "{confirmation:?}: {:#?}",
            res
        );
        assert_team_not_found(&project_id, &team_id);
    }
}

#[test]
fn test_registration_with_the_age_confirmation_works() {
    let project_id = project_with_age_condition();
    let team_id = Uuid::new_v4();
    let mut payload = registration(&Uuid::new_v4());
    payload["adult_confirmed"] = json!(true);

    let res = register(&project_id, &team_id, payload);

    assert!(res.status().is_success(), "Response: {:#?}", res);
    assert_eq!(get_team(&project_id, &team_id)["name"], "TestTeam");
}

#[test]
fn test_the_age_confirmation_is_not_needed_when_the_event_does_not_ask() {
    let project_id = open_project();
    let team_id = Uuid::new_v4();

    let res = register(&project_id, &team_id, registration(&Uuid::new_v4()));

    assert!(res.status().is_success(), "Response: {:#?}", res);
}

// ---------------------------------------------------------------------------
// The secret of the team is chosen by the browser: it has to be random
// ---------------------------------------------------------------------------

#[test]
fn test_a_guessable_secret_is_refused() {
    let project_id = open_project();
    let guessable = [
        // nil
        "00000000-0000-0000-0000-000000000000",
        // time based (version 1)
        "c232ab00-9414-11ec-b3c8-9f6bdeced846",
        // name based (version 5)
        "886313e1-3b8a-5372-9b90-0c9aee199e5d",
    ];
    for secret in guessable {
        let team_id = Uuid::new_v4();
        let mut payload = registration(&Uuid::new_v4());
        payload["access_token"] = json!(secret);

        let res = register(&project_id, &team_id, payload);

        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "{secret}: {:#?}",
            res
        );
        assert_team_not_found(&project_id, &team_id);
    }
}

#[test]
fn test_a_secret_that_is_not_a_uuid_is_refused() {
    let project_id = open_project();
    for secret in [json!("not-a-uuid"), json!(""), json!(12345), json!(null)] {
        let team_id = Uuid::new_v4();
        let mut payload = registration(&Uuid::new_v4());
        payload["access_token"] = secret.clone();

        let res = register(&project_id, &team_id, payload);

        assert!(res.status().is_client_error(), "{secret}: {:#?}", res);
        assert_team_not_found(&project_id, &team_id);
    }
}

#[test]
fn test_a_registration_without_secret_is_refused() {
    let project_id = open_project();
    let team_id = Uuid::new_v4();
    let mut payload = registration(&Uuid::new_v4());
    payload.as_object_mut().unwrap().remove("access_token");

    let res = register(&project_id, &team_id, payload);

    assert!(res.status().is_client_error(), "Response: {:#?}", res);
    assert_team_not_found(&project_id, &team_id);
}

// ---------------------------------------------------------------------------
// Values the form never sends
// ---------------------------------------------------------------------------

#[test]
fn test_values_beyond_the_limits_are_refused() {
    let project_id = open_project();
    let cases: Vec<(&str, serde_json::Value)> = vec![
        ("name", json!("")),
        ("name", json!("n".repeat(201))),
        ("members", json!(0)),
        ("members", json!(256)),
        ("members", json!(-1)),
        ("members", json!("two")),
        ("phone", json!("1".repeat(51))),
        ("diets", json!("d".repeat(501))),
        ("mail", json!("not-an-email")),
        ("mail", json!("two@@example.com")),
        ("contact_name", json!("c".repeat(201))),
    ];

    for (field, value) in cases {
        let team_id = Uuid::new_v4();
        let mut payload = registration(&Uuid::new_v4());
        payload[field] = value.clone();

        let res = register(&project_id, &team_id, payload);

        assert!(
            res.status().is_client_error(),
            "{field} = {:.30}: {:#?}",
            value.to_string(),
            res
        );
        assert_team_not_found(&project_id, &team_id);
    }
}

#[test]
fn test_values_on_the_limits_are_accepted() {
    let project_id = open_project();
    let team_id = Uuid::new_v4();
    let mut payload = registration(&Uuid::new_v4());
    payload["name"] = json!("n".repeat(200));
    payload["members"] = json!(255);
    payload["phone"] = json!("1".repeat(50));
    payload["contact_name"] = json!("c".repeat(200));

    let res = register(&project_id, &team_id, payload);

    assert!(res.status().is_success(), "Response: {:#?}", res);
}

#[test]
fn test_the_same_team_id_cannot_be_registered_with_another_secret() {
    let project_id = open_project();
    let team_id = Uuid::new_v4();
    let first = register(&project_id, &team_id, registration(&Uuid::new_v4()));
    assert!(first.status().is_success(), "Response: {:#?}", first);

    let mut takeover = registration(&Uuid::new_v4());
    takeover["name"] = json!("Takeover");
    let res = register(&project_id, &team_id, takeover);

    assert!(!res.status().is_success(), "Response: {:#?}", res);
    assert_eq!(get_team(&project_id, &team_id)["name"], "TestTeam");
}

#[test]
fn test_a_project_without_share_config_takes_no_registration() {
    let project_id = create_project();
    let team_id = Uuid::new_v4();

    let res = register(&project_id, &team_id, registration(&Uuid::new_v4()));

    assert!(res.status().is_client_error(), "Response: {:#?}", res);
    assert_team_not_found(&project_id, &team_id);
}

#[test]
fn test_a_project_that_does_not_exist_takes_no_registration() {
    let res = register(
        &Uuid::new_v4(),
        &Uuid::new_v4(),
        registration(&Uuid::new_v4()),
    );

    assert!(res.status().is_client_error(), "Response: {:#?}", res);
}
