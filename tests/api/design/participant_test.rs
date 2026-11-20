use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;
use crate::{
    auth::get_user_1,
    team::self_service::{create_self_service_team, execute_cancel},
};

/// (project, team, team token, owner token) with a team that registered itself.
fn setup() -> (Uuid, Uuid, String, String) {
    let (project, team, access_token) = create_self_service_team(false);
    let (owner, _) = get_user_1();
    (project, team, access_token, owner)
}

fn header<'a>(res: &'a reqwest::blocking::Response, name: &str) -> &'a str {
    res.headers().get(name).unwrap().to_str().unwrap()
}

#[test]
fn test_participant_sees_the_active_design_only() {
    let (project, team, token, owner) = setup();

    // nothing active yet
    let res = team_design(&project, &team, Some(&token));
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert!(res.json::<Value>().unwrap()["error"].is_string());

    let image = Uuid::new_v4();
    upload_ok(&project, &image, &owner, png(12, 8));
    let draft = create_design_ok(&project, &owner, &sample_design());
    let mut live_design = design_with_upload(&image);
    live_design["name"] = json!("Live");
    let live = create_design_ok(&project, &owner, &live_design);

    // a draft is invisible while another design is not active either
    assert_eq!(
        team_design(&project, &team, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );

    activate(&project, &live, &owner);
    let res = team_design(&project, &team, Some(&token));
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        header(&res, "content-type"),
        "application/json; charset=utf-8"
    );
    assert_eq!(header(&res, "x-content-type-options"), "nosniff");
    assert_eq!(header(&res, "cache-control"), "private, no-cache");
    assert!(header(&res, "etag").starts_with('"'));
    let body: Value = res.json().unwrap();
    assert_eq!(body["name"], "Live");
    // exactly the design: no ids of the design, revisions, timestamps or owner data
    let keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut expected = vec![
        "version",
        "name",
        "ratio",
        "background_color",
        "background_image",
        "elements",
        "images",
    ];
    let mut sorted = keys.clone();
    sorted.sort();
    expected.sort();
    assert_eq!(sorted, expected);
    let text = body.to_string();
    assert!(!text.contains(&draft.to_string()) && !text.contains(&live.to_string()));
    assert!(!text.contains("mail") && !text.contains("user"));
    let upload_entry = body["images"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == json!(image))
        .unwrap();
    assert_eq!(upload_entry["width"], 12);

    // the image of the active design can be fetched, with the safe headers
    let res = team_image(&project, &team, &image, Some(&token));
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(header(&res, "content-type"), "image/png");
    assert_eq!(header(&res, "x-content-type-options"), "nosniff");
    assert_eq!(
        header(&res, "content-security-policy"),
        "default-src 'none'; sandbox"
    );
    assert_eq!(header(&res, "content-disposition"), "inline");
    assert!(header(&res, "cache-control").contains("immutable"));
    assert!(image::load_from_memory(&res.bytes().unwrap()).is_ok());

    // switching to another design: the old design's image is no longer reachable
    activate(&project, &draft, &owner);
    let res = team_design(&project, &team, Some(&token));
    assert_eq!(res.json::<Value>().unwrap()["name"], "Classic timeline");
    assert_eq!(
        team_image(&project, &team, &image, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );

    // clearing the active design
    set_active(&project, &owner, &json!({ "design_id": null }));
    assert_eq!(
        team_design(&project, &team, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_participant_cannot_fetch_unreferenced_or_unknown_images() {
    let (project, team, token, owner) = setup();
    let uploaded_only = Uuid::new_v4();
    upload_ok(&project, &uploaded_only, &owner, png(8, 8));
    let design = create_design_ok(&project, &owner, &sample_design());
    activate(&project, &design, &owner);

    assert_eq!(
        team_image(&project, &team, &uploaded_only, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_image(&project, &team, &Uuid::new_v4(), Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_etag_revalidation_for_participants() {
    let (project, team, token, owner) = setup();
    let design = create_design_ok(&project, &owner, &sample_design());
    activate(&project, &design, &owner);

    let res = team_design(&project, &team, Some(&token));
    let etag = header(&res, "etag").to_string();
    let res = request(
        Method::GET,
        &format!("/project/{project}/team/{team}/design"),
        None,
    )
    .header("x-access-token", &token)
    .header("if-none-match", &etag)
    .send()
    .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_MODIFIED);

    // a change gives a new ETag
    let mut changed = sample_design();
    changed["name"] = json!("Changed");
    patch_design(&project, &design, &owner, Some("\"1\""), &changed);
    let res = team_design(&project, &team, Some(&token));
    assert_ne!(header(&res, "etag"), etag);
}

#[test]
fn test_wrong_or_missing_credentials() {
    let (project, team, token, owner) = setup();
    let design = create_design_ok(&project, &owner, &sample_design());
    activate(&project, &design, &owner);

    // no credentials
    assert_eq!(
        team_design(&project, &team, None).status(),
        StatusCode::BAD_REQUEST
    );
    // wrong token: same answer as an unknown team
    let wrong = team_design(&project, &team, Some("wrong-token"));
    let unknown_team = team_design(&project, &Uuid::new_v4(), Some(&token));
    assert_eq!(wrong.status(), StatusCode::NOT_FOUND);
    assert_eq!(unknown_team.status(), StatusCode::NOT_FOUND);
    assert_eq!(wrong.text().unwrap(), unknown_team.text().unwrap());
    // a prefix or a longer variant of the token is wrong as well
    assert_eq!(
        team_design(&project, &team, Some(&token[..token.len() - 1])).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_design(&project, &team, Some(&format!("{token}x"))).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_design(&project, &team, Some("")).status(),
        StatusCode::NOT_FOUND
    );
    // images need the same credentials
    let image = Uuid::new_v4();
    assert_eq!(
        team_image(&project, &team, &image, None).status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        team_image(&project, &team, &image, Some("wrong")).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_token_in_the_query_string_is_not_accepted() {
    let (project, team, token, owner) = setup();
    let design = create_design_ok(&project, &owner, &sample_design());
    activate(&project, &design, &owner);
    for name in ["x-access-token", "access_token", "token"] {
        let res = request(
            Method::GET,
            &format!("/project/{project}/team/{team}/design?{name}={token}"),
            None,
        )
        .send()
        .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{name}");
    }
}

#[test]
fn test_token_of_another_team_or_project_does_not_work() {
    let (project, team, token, owner) = setup();
    let design = create_design_ok(&project, &owner, &sample_design());
    activate(&project, &design, &owner);

    // a team of ANOTHER project, with its own active design
    let (other_project, other_team, other_token) = create_self_service_team(false);
    let other_design = create_design_ok(&other_project, &owner, &sample_design());
    activate(&other_project, &other_design, &owner);

    // my token against the other project / team
    assert_eq!(
        team_design(&other_project, &other_team, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_design(&other_project, &team, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_design(&project, &other_team, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
    // the other team's token against my project
    assert_eq!(
        team_design(&project, &team, Some(&other_token)).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_design(&project, &other_team, Some(&other_token)).status(),
        StatusCode::NOT_FOUND
    );
    // each token works for its own team
    assert_eq!(
        team_design(&project, &team, Some(&token)).status(),
        StatusCode::OK
    );
    assert_eq!(
        team_design(&other_project, &other_team, Some(&other_token)).status(),
        StatusCode::OK
    );
}

#[test]
fn test_team_token_can_never_write() {
    let (project, team, token, owner) = setup();
    let design = create_design_ok(&project, &owner, &sample_design());
    let image = Uuid::new_v4();
    let attempts = [
        (Method::POST, design_path(&project, &Uuid::new_v4())),
        (Method::PATCH, design_path(&project, &design)),
        (Method::DELETE, design_path(&project, &design)),
        (Method::PATCH, active_design_path(&project)),
        (Method::POST, image_path(&project, &image)),
        (Method::DELETE, image_path(&project, &image)),
        (Method::GET, designs_path(&project)),
        (Method::GET, design_path(&project, &design)),
        (Method::GET, image_path(&project, &image)),
        // write methods on the participant routes do not exist
        (
            Method::PUT,
            format!("/project/{project}/team/{team}/design"),
        ),
        (
            Method::POST,
            format!("/project/{project}/team/{team}/design"),
        ),
        (
            Method::DELETE,
            format!("/project/{project}/team/{team}/design"),
        ),
    ];
    for (method, path) in attempts {
        let res = request(method.clone(), &path, None)
            .header("x-access-token", &token)
            .header("content-type", "application/json")
            .body(sample_design().to_string())
            .send()
            .unwrap();
        assert!(
            matches!(
                res.status(),
                StatusCode::UNAUTHORIZED | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{method} {path} -> {}",
            res.status()
        );
    }
    // the design is unchanged and still there
    let got: Value = get_design(&project, &design, &owner).json().unwrap();
    assert_eq!(got["name"], "Classic timeline");
}

#[test]
fn test_canceled_team_gets_no_data_only_the_information() {
    let (project, team, token, owner) = setup();
    let design = create_design_ok(&project, &owner, &sample_design());
    activate(&project, &design, &owner);
    assert_eq!(
        team_design(&project, &team, Some(&token)).status(),
        StatusCode::OK
    );

    execute_cancel(&project, &team, None, Some(&token), None);

    let res = team_design(&project, &team, Some(&token));
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let msg = error_of(res);
    assert!(msg.to_lowercase().contains("canceled"), "{msg}");
    assert!(!msg.contains("Classic"));
    assert_eq!(
        team_image(&project, &team, &Uuid::new_v4(), Some(&token)).status(),
        StatusCode::CONFLICT
    );

    // the plan is closed to the canceled team as well
    let res = request(
        Method::GET,
        &format!("/project/{project}/team/{team}/plan"),
        None,
    )
    .header("x-access-token", &token)
    .send()
    .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // the owner still sees it (preview)
    let res = request(
        Method::GET,
        &format!("/project/{project}/team/{team}/design"),
        Some(&owner),
    )
    .send()
    .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[test]
fn test_owner_preview_with_bearer() {
    let (project, team, _token, owner) = setup();
    let design = create_design_ok(&project, &owner, &sample_design());
    activate(&project, &design, &owner);
    let path = format!("/project/{project}/team/{team}/design");

    let res = request(Method::GET, &path, Some(&owner)).send().unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    // another user cannot preview
    let (stranger, _) = crate::auth::get_user_2();
    let res = request(Method::GET, &path, Some(&stranger)).send().unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    // garbage bearer
    let res = request(Method::GET, &path, Some("not.a.jwt"))
        .send()
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn test_deleted_design_disappears_for_participants() {
    let (project, team, token, owner) = setup();
    let image = Uuid::new_v4();
    upload_ok(&project, &image, &owner, png(8, 8));
    let design = create_design_ok(&project, &owner, &design_with_upload(&image));
    activate(&project, &design, &owner);
    assert_eq!(
        team_image(&project, &team, &image, Some(&token)).status(),
        StatusCode::OK
    );

    delete_design(&project, &design, &owner);
    assert_eq!(
        team_design(&project, &team, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        team_image(&project, &team, &image, Some(&token)).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_cors_allows_if_match_and_exposes_etag() {
    let (project, _team, _token, owner) = setup();
    let design = create_design_ok(&project, &owner, &sample_design());
    let path = design_path(&project, &design);

    // preflight for a PUT with If-Match
    let res = request(Method::OPTIONS, &path, None)
        .header("origin", "http://localhost:8080")
        .header("access-control-request-method", "PUT")
        .header(
            "access-control-request-headers",
            "authorization,content-type,if-match,x-access-token",
        )
        .send()
        .unwrap();
    assert!(res.status().is_success(), "{}", res.status());
    let allowed = header(&res, "access-control-allow-headers").to_ascii_lowercase();
    assert!(allowed.contains("if-match"), "{allowed}");

    // the actual response exposes ETag (and Retry-After) to the script
    let res = request(Method::GET, &path, Some(&owner))
        .header("origin", "http://localhost:8080")
        .send()
        .unwrap();
    let exposed = header(&res, "access-control-expose-headers").to_ascii_lowercase();
    assert!(
        exposed.contains("etag") && exposed.contains("retry-after"),
        "{exposed}"
    );
}
