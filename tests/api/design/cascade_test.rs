//! What happens to designs and images when their owner objects disappear.
//! (Row level checks of the deletion live in `application/db_tests.rs`.)

use reqwest::{Method, StatusCode};
use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::{auth::get_user_1, team::self_service::create_self_service_team};

#[test]
fn test_deleting_the_project_removes_designs_and_images_for_everyone() {
    let (project, team, token) = create_self_service_team(false);
    let (owner, _) = get_user_1();

    let image = Uuid::new_v4();
    upload_ok(&project, &image, &owner, png(8, 8));
    let design = create_design_ok(&project, &owner, &design_with_upload(&image));
    activate(&project, &design, &owner);
    let orphan = Uuid::new_v4();
    upload_ok(&project, &orphan, &owner, png(9, 9));
    assert_eq!(
        team_design(&project, &team, Some(&token)).status(),
        StatusCode::OK
    );

    let res = request(Method::DELETE, &format!("/project/{project}"), Some(&owner))
        .send()
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    assert_eq!(
        get_design(&project, &design, &owner).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        list_designs(&project, &owner).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_image(&project, &image, &owner).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_image(&project, &orphan, &owner).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_design(&project, &team, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_image(&project, &team, &image, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
    // the id can not be reused to reach anything of the old project
    assert_eq!(
        upload(&project, &image, &owner, png(8, 8)).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_deleting_a_project_with_teams_works() {
    // Used to fail with a foreign key violation (HTTP 500).
    let (project, team, token) = create_self_service_team(false);
    let (owner, _) = get_user_1();
    let res = request(Method::DELETE, &format!("/project/{project}"), Some(&owner))
        .send()
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    // the token of a deleted team opens nothing
    let res = request(
        Method::GET,
        &format!("/project/{project}/team/{team}"),
        None,
    )
    .header("x-access-token", &token)
    .send()
    .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[test]
fn test_deleting_a_team_with_a_note_works() {
    let (project, team, _token) = create_self_service_team(false);
    let (owner, _) = get_user_1();
    let res = request(
        Method::POST,
        &format!("/project/{project}/team/{team}/note/{}", Uuid::new_v4()),
        Some(&owner),
    )
    .header("content-type", "application/json")
    .body(json!({ "headline": "Allergy", "content": "Nuts" }).to_string())
    .send()
    .unwrap();
    assert!(res.status().is_success(), "{}", res.status());

    let res = request(
        Method::DELETE,
        &format!("/project/{project}/team/{team}"),
        Some(&owner),
    )
    .send()
    .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}
