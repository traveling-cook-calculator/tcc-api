//! Making a member the main contact (`POST …/person/{id}/primary`).
//!
//! Like the other tests of this suite these run against a started server; they are written for the
//! organiser (Bearer token), who may do everything the team key may.

use reqwest::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{auth::get_user_1, get_client, team::setup};

fn persons_url(base: &str, project_id: &Uuid, team_id: &Uuid) -> String {
    format!("{base}/project/{project_id}/team/{team_id}/person")
}

fn add_member(project_id: &Uuid, team_id: &Uuid, token: &str, name: &str) -> Value {
    let (client, base) = get_client();
    let res = client
        .post(persons_url(&base, project_id, team_id))
        .bearer_auth(token)
        .json(&json!({ "name": name }))
        .send()
        .unwrap();
    assert!(res.status().is_success(), "Response: {:#?}", res);
    res.json().unwrap()
}

fn list(project_id: &Uuid, team_id: &Uuid, token: &str) -> Vec<Value> {
    let (client, base) = get_client();
    let res = client
        .get(persons_url(&base, project_id, team_id))
        .bearer_auth(token)
        .send()
        .unwrap();
    assert!(res.status().is_success(), "Response: {:#?}", res);
    res.json().unwrap()
}

fn make_primary(
    project_id: &Uuid,
    team_id: &Uuid,
    person_id: &str,
    token: &str,
) -> reqwest::blocking::Response {
    let (client, base) = get_client();
    client
        .post(format!(
            "{}/{person_id}/primary",
            persons_url(&base, project_id, team_id)
        ))
        .bearer_auth(token)
        .send()
        .unwrap()
}

#[test]
fn test_make_member_the_main_contact() {
    let (project_id, team_id) = setup();
    let (token, _) = get_user_1();
    let member = add_member(&project_id, &team_id, &token, "Ben");
    let member_id = member["id"].as_str().unwrap().to_string();

    let res = make_primary(&project_id, &team_id, &member_id, &token);
    assert_eq!(res.status(), StatusCode::OK, "Response: {:#?}", res);
    let promoted: Value = res.json().unwrap();
    assert_eq!(promoted["is_primary"], json!(true));

    let persons = list(&project_id, &team_id, &token);
    assert_eq!(persons.len(), 2);
    assert_eq!(
        persons
            .iter()
            .filter(|p| p["is_primary"] == json!(true))
            .count(),
        1
    );
    let ben = persons
        .iter()
        .find(|p| p["id"] == json!(member_id))
        .unwrap();
    assert_eq!(ben["is_primary"], json!(true));
    // The former main contact is a member with a key of their own now.
    let former = persons
        .iter()
        .find(|p| p["id"] != json!(member_id))
        .unwrap();
    assert_eq!(former["is_primary"], json!(false));
    assert!(
        former["access_token"].is_string(),
        "the former main contact needs an own key: {former:#?}"
    );
}

#[test]
fn test_make_the_main_contact_the_main_contact_again() {
    let (project_id, team_id) = setup();
    let (token, _) = get_user_1();
    let main = list(&project_id, &team_id, &token)
        .into_iter()
        .find(|p| p["is_primary"] == json!(true))
        .unwrap();
    let res = make_primary(&project_id, &team_id, main["id"].as_str().unwrap(), &token);
    assert_eq!(res.status(), StatusCode::OK, "Response: {:#?}", res);
}

#[test]
fn test_make_unknown_person_the_main_contact() {
    let (project_id, team_id) = setup();
    let (token, _) = get_user_1();
    let res = make_primary(&project_id, &team_id, &Uuid::new_v4().to_string(), &token);
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);
}

#[test]
fn test_the_main_contact_can_be_removed_after_somebody_else_took_over() {
    let (project_id, team_id) = setup();
    let (token, _) = get_user_1();
    let former = list(&project_id, &team_id, &token)
        .into_iter()
        .find(|p| p["is_primary"] == json!(true))
        .unwrap();
    let member = add_member(&project_id, &team_id, &token, "Ben");
    assert!(
        make_primary(
            &project_id,
            &team_id,
            member["id"].as_str().unwrap(),
            &token
        )
        .status()
        .is_success()
    );

    let (client, base) = get_client();
    let res = client
        .delete(format!(
            "{}/{}",
            persons_url(&base, &project_id, &team_id),
            former["id"].as_str().unwrap()
        ))
        .bearer_auth(&token)
        .send()
        .unwrap();
    assert!(res.status().is_success(), "Response: {:#?}", res);
    assert_eq!(list(&project_id, &team_id, &token).len(), 1);
}
