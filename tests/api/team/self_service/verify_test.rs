use reqwest::StatusCode;
use uuid::Uuid;

use crate::{
    auth::get_user_1,
    create_project,
    email::{
        create_self_service_team_with_mail, extract_access_token_from_body,
        extract_verify_secret_from_body, message_body, unique_test_email, wait_for_message_to,
    },
    sharing::post_test::create_share_config_default,
    team::self_service::{
        create_self_service_team, execute_get_dual_auth, execute_resend_verification,
        execute_verify,
    },
};

/// Registers a team with a mail address and returns what its owner gets: the team id, the
/// access token and the secret from the confirmation link of the invitation mail.
fn register_with_mail() -> (Uuid, Uuid, String, String, String) {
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
    let mail = unique_test_email("verify");
    let team_id = create_self_service_team_with_mail(&project_id, &mail);
    let body = message_body(&wait_for_message_to(&mail, 15));
    let token = extract_access_token_from_body(&body);
    let secret = extract_verify_secret_from_body(&body)
        .unwrap_or_else(|| panic!("the invitation mail has no confirmation link:\n{body}"));
    (project_id, team_id, token, secret, mail)
}

fn verified(project_id: &Uuid, team_id: &Uuid) -> bool {
    let (admin_token, _) = get_user_1();
    let res = execute_get_dual_auth(project_id, team_id, Some(&admin_token), None);
    let team: serde_json::Value = res.json().expect("Failed to parse JSON");
    team.get("email_verified_at").is_some_and(|v| v.is_string())
}

#[test]
fn test_verify_with_the_secret_of_the_mail() {
    let (project_id, team_id, token, secret, _) = register_with_mail();
    assert!(!verified(&project_id, &team_id));

    let res = execute_verify(&project_id, &team_id, Some(&token), &secret);
    assert!(res.status().is_success(), "Response: {:#?}", res);
    assert!(verified(&project_id, &team_id));
}

/// The link the guest keeps (token only) must not be able to confirm the address.
#[test]
fn test_the_token_alone_cannot_verify() {
    let (project_id, team_id, token, _, _) = register_with_mail();

    let res = execute_verify(
        &project_id,
        &team_id,
        Some(&token),
        &Uuid::new_v4().to_string(),
    );
    assert_eq!(res.status(), StatusCode::FORBIDDEN, "Response: {:#?}", res);
    assert!(!verified(&project_id, &team_id));
}

/// The secret is useless without the matching team token, too.
#[test]
fn test_the_secret_of_another_team_does_not_work() {
    let (project_id, team_id, _, _, _) = register_with_mail();
    let (_, _, other_token, other_secret, _) = register_with_mail();

    let res = execute_verify(&project_id, &team_id, Some(&other_token), &other_secret);
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);
    assert!(!verified(&project_id, &team_id));
}

/// A new invitation mail replaces the secret: the old link is dead, the new one works.
#[test]
fn test_a_resent_mail_replaces_the_secret() {
    let (project_id, team_id, token, old_secret, mail) = register_with_mail();
    let (admin_token, _) = get_user_1();

    let res = execute_resend_verification(&project_id, &team_id, Some(&admin_token), None);
    assert!(res.status().is_success(), "Response: {:#?}", res);
    crate::email::wait_for_message_count(&mail, 2, 15);
    let newest = crate::email::wait_for_message_to(&mail, 15);
    let new_secret = extract_verify_secret_from_body(&message_body(&newest)).expect("new secret");
    assert_ne!(old_secret, new_secret);

    let res = execute_verify(&project_id, &team_id, Some(&token), &old_secret);
    assert_eq!(res.status(), StatusCode::FORBIDDEN, "Response: {:#?}", res);
    let res = execute_verify(&project_id, &team_id, Some(&token), &new_secret);
    assert!(res.status().is_success(), "Response: {:#?}", res);
}

/// `verify` is participant-only: no credential at all is rejected.
#[test]
fn test_verify_team_requires_access_token() {
    let (project_id, team_id, _) = create_self_service_team(false);

    let res = execute_verify(&project_id, &team_id, None, "x");
    assert_eq!(
        res.status(),
        StatusCode::BAD_REQUEST,
        "Response: {:#?}",
        res
    );
}

#[test]
fn test_verify_team_wrong_token_for_path() {
    let (project_id, team_id, _) = create_self_service_team(false);
    let (_, _, other_token) = create_self_service_team(false);

    let res = execute_verify(&project_id, &team_id, Some(&other_token), "x");
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "Response: {:#?}", res);
}

/// Confirming twice is harmless; the edit deadline does not apply to it.
#[test]
fn test_verify_twice_is_not_an_error() {
    let (project_id, team_id, token, secret, _) = register_with_mail();
    for _ in 0..2 {
        let res = execute_verify(&project_id, &team_id, Some(&token), &secret);
        assert!(res.status().is_success(), "Response: {:#?}", res);
    }
}
