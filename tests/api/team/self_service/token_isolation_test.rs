//! A team's secret (`X-Access-Token`) opens exactly one team. These tests try to use it for more:
//! another team (of the same or another project), writing with the wrong secret, secrets that
//! are not secrets at all, a secret in the address, and the status of the team.
//!
//! A refused secret always answers like an unknown team (`404`), so nobody learns which teams
//! exist; a request without any credentials is a `400` (missing header) and a request with a
//! token that is not a JWT is a `401`.

use reqwest::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::{
    create_self_service_team, create_self_service_team_in, execute_get_dual_auth,
    execute_patch_dual_auth, team_update_payload_with_mail,
};
use crate::{
    auth::get_user_1, get_client, sharing::post_test::create_share_config_default, team::get_team,
};

fn payload_named(name: &str) -> serde_json::Value {
    let mut payload = team_update_payload_with_mail("someone@example.com");
    payload["name"] = json!(name);
    payload
}

#[test]
fn test_patch_team_wrong_token_for_path() {
    let (project_id, team_id, _) = create_self_service_team(false);
    let (_, _, token_of_another_project) = create_self_service_team(false);

    let res = execute_patch_dual_auth(
        &project_id,
        &team_id,
        &payload_named("Hacked"),
        None,
        Some(&token_of_another_project),
    );

    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);
    assert_eq!(get_team(&project_id, &team_id)["name"], "TestTeam");
}

#[test]
fn test_patch_team_with_the_secret_of_a_sibling_team() {
    let (project_id, team_id, _) = create_self_service_team(false);
    let (sibling_id, sibling_token) = create_self_service_team_in(&project_id, false);

    let res = execute_patch_dual_auth(
        &project_id,
        &team_id,
        &payload_named("Hacked"),
        None,
        Some(&sibling_token),
    );
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);
    assert_eq!(get_team(&project_id, &team_id)["name"], "TestTeam");

    // The secret still works for the team it belongs to.
    let own = execute_patch_dual_auth(
        &project_id,
        &sibling_id,
        &payload_named("Renamed"),
        None,
        Some(&sibling_token),
    );
    assert!(own.status().is_success(), "Response: {:#?}", own);
    assert_eq!(get_team(&project_id, &sibling_id)["name"], "Renamed");
    assert_eq!(get_team(&project_id, &team_id)["name"], "TestTeam");
}

#[test]
fn test_get_team_with_the_secret_of_a_sibling_team() {
    let (project_id, team_id, _) = create_self_service_team(false);
    let (_, sibling_token) = create_self_service_team_in(&project_id, false);

    let res = execute_get_dual_auth(&project_id, &team_id, None, Some(&sibling_token));

    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);
}

#[test]
fn test_the_secret_does_not_open_a_team_that_does_not_exist() {
    let (project_id, _, token) = create_self_service_team(false);

    let res = execute_get_dual_auth(&project_id, &Uuid::new_v4(), None, Some(&token));
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);

    let unknown_project =
        execute_get_dual_auth(&Uuid::new_v4(), &Uuid::new_v4(), None, Some(&token));
    assert_eq!(
        unknown_project.status(),
        StatusCode::NOT_FOUND,
        "Response: {:#?}",
        unknown_project
    );
}

#[test]
fn test_a_secret_in_the_address_is_not_a_secret() {
    let (project_id, team_id, token) = create_self_service_team(false);
    let (client, base_url) = get_client();

    for query in [
        format!("access_token={token}"),
        format!("accessToken={token}"),
        format!("token={token}"),
        format!("x-access-token={token}"),
    ] {
        let res = client
            .get(format!(
                "{base_url}/project/{project_id}/team/{team_id}?{query}"
            ))
            .header("x-forwarded-for", "127.0.0.1")
            .send()
            .expect("Failed to send request");
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "?{query}: {:#?}",
            res
        );
    }
}

#[test]
fn test_values_that_are_not_the_secret_are_refused_and_change_nothing() {
    let (project_id, team_id, token) = create_self_service_team(false);
    let guesses = [
        String::new(),
        " ".to_string(),
        "null".to_string(),
        "not-a-uuid".to_string(),
        Uuid::nil().to_string(),
        Uuid::new_v4().to_string(),
        format!("{token}0"),
        token.chars().rev().collect::<String>(),
        "' OR '1'='1".to_string(),
        "a".repeat(10_000),
    ];

    for guess in guesses {
        let read = execute_get_dual_auth(&project_id, &team_id, None, Some(&guess));
        assert!(
            matches!(
                read.status(),
                StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST
            ),
            "reading with {guess:.20?}: {:#?}",
            read
        );
        let write = execute_patch_dual_auth(
            &project_id,
            &team_id,
            &payload_named("Hacked"),
            None,
            Some(&guess),
        );
        assert!(
            matches!(
                write.status(),
                StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST
            ),
            "writing with {guess:.20?}: {:#?}",
            write
        );
    }
    assert_eq!(get_team(&project_id, &team_id)["name"], "TestTeam");
}

#[test]
fn test_the_secret_wins_nothing_when_the_bearer_token_is_broken() {
    let (project_id, team_id, token) = create_self_service_team(false);

    let res = execute_get_dual_auth(&project_id, &team_id, Some("not.a.jwt"), Some(&token));

    // A bearer token that is sent has to be valid, the secret does not make up for it.
    assert_eq!(
        res.status(),
        StatusCode::UNAUTHORIZED,
        "Response: {:#?}",
        res
    );
}

#[test]
fn test_a_guest_cannot_choose_the_status_of_the_team() {
    let project_id = crate::create_project();
    let (admin_token, _) = get_user_1();
    // Every registration has to be reviewed by the organizer first.
    create_share_config_default(
        &project_id,
        &admin_token,
        false,
        true,
        &vec![],
        &None,
        &None,
    );
    let (team_id, token) = create_self_service_team_in(&project_id, false);
    assert_eq!(get_team(&project_id, &team_id)["status"], "review");

    for status in ["active", "canceled", "review"] {
        let mut payload = payload_named("Still waiting");
        payload["status"] = json!(status);
        let res = execute_patch_dual_auth(&project_id, &team_id, &payload, None, Some(&token));
        assert!(
            res.status().is_success() || res.status() == StatusCode::BAD_REQUEST,
            "status {status}: {:#?}",
            res
        );
        assert_eq!(
            get_team(&project_id, &team_id)["status"],
            "review",
            "a guest sent status {status}"
        );
    }
}

#[test]
fn test_the_organizer_may_choose_the_status() {
    let project_id = crate::create_project();
    let (admin_token, _) = get_user_1();
    create_share_config_default(
        &project_id,
        &admin_token,
        false,
        true,
        &vec![],
        &None,
        &None,
    );
    let (team_id, _) = create_self_service_team_in(&project_id, false);

    let mut payload = payload_named("Approved");
    payload["status"] = json!("active");
    let res = execute_patch_dual_auth(&project_id, &team_id, &payload, Some(&admin_token), None);

    assert!(res.status().is_success(), "Response: {:#?}", res);
    assert_eq!(get_team(&project_id, &team_id)["status"], "active");
}
