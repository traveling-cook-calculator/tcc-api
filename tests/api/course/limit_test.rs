//! The limits of the courses of a project: at most three, a name of 1 to 200 characters and a
//! time of the form `HH:MM`. The client sends exactly what it shows, so these are the checks that
//! stand between a hand-made request and the data.

use reqwest::StatusCode;
use serde_json::json;
use uuid::Uuid;

use crate::{auth::get_user_1, create_project, get_client};

fn create(
    project_id: &Uuid,
    course_id: &Uuid,
    payload: &serde_json::Value,
) -> reqwest::blocking::Response {
    let (token, _) = get_user_1();
    let (client, base_url) = get_client();
    client
        .post(format!(
            "{base_url}/project/{project_id}/course/{course_id}"
        ))
        .header("authorization", format!("Bearer {token}"))
        .header("x-forwarded-for", "127.0.0.1")
        .json(payload)
        .send()
        .expect("Failed to send request")
}

fn delete(project_id: &Uuid, course_id: &Uuid) -> reqwest::blocking::Response {
    let (token, _) = get_user_1();
    let (client, base_url) = get_client();
    client
        .delete(format!(
            "{base_url}/project/{project_id}/course/{course_id}"
        ))
        .header("authorization", format!("Bearer {token}"))
        .header("x-forwarded-for", "127.0.0.1")
        .send()
        .expect("Failed to send request")
}

fn course_count(project_id: &Uuid) -> usize {
    let (token, _) = get_user_1();
    let (client, base_url) = get_client();
    let res = client
        .get(format!("{base_url}/project/{project_id}/courses"))
        .header("authorization", format!("Bearer {token}"))
        .header("x-forwarded-for", "127.0.0.1")
        .send()
        .expect("Failed to send request");
    assert!(res.status().is_success(), "Response: {:#?}", res);
    let json: serde_json::Value = res.json().expect("Failed to parse JSON");
    json.as_array()
        .or_else(|| json["data"].as_array())
        .map(|courses| courses.len())
        .expect("a list of courses")
}

fn course(name: &str, time: &str) -> serde_json::Value {
    json!({ "name": name, "time": time })
}

#[test]
fn test_a_project_has_at_most_three_courses() {
    let project_id = create_project();
    for (name, time) in [
        ("Starter", "18:00"),
        ("Main course", "20:00"),
        ("Dessert", "22:00"),
    ] {
        let res = create(&project_id, &Uuid::new_v4(), &course(name, time));
        assert!(res.status().is_success(), "{name}: {:#?}", res);
    }

    let res = create(&project_id, &Uuid::new_v4(), &course("Night cap", "23:00"));

    assert_eq!(
        res.status(),
        StatusCode::BAD_REQUEST,
        "Response: {:#?}",
        res
    );
    assert_eq!(course_count(&project_id), 3);
}

#[test]
fn test_a_deleted_course_makes_room_for_a_new_one() {
    let project_id = create_project();
    let ids: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
    for (id, time) in ids.iter().zip(["18:00", "20:00", "22:00"]) {
        assert!(
            create(&project_id, id, &course("Course", time))
                .status()
                .is_success()
        );
    }
    assert!(delete(&project_id, &ids[1]).status().is_success());

    let res = create(
        &project_id,
        &Uuid::new_v4(),
        &course("Replacement", "20:30"),
    );

    assert!(res.status().is_success(), "Response: {:#?}", res);
    assert_eq!(course_count(&project_id), 3);
}

#[test]
fn test_sending_the_same_course_again_does_not_count_twice() {
    let project_id = create_project();
    let course_id = Uuid::new_v4();
    for _ in 0..4 {
        let res = create(&project_id, &course_id, &course("Starter", "18:00"));
        assert!(res.status().is_success(), "Response: {:#?}", res);
    }

    assert_eq!(course_count(&project_id), 1);
}

#[test]
fn test_names_of_one_to_two_hundred_characters_are_accepted() {
    let project_id = create_project();
    for name in ["S".to_string(), "S".repeat(200)] {
        let res = create(&project_id, &Uuid::new_v4(), &course(&name, "18:00"));
        assert!(
            res.status().is_success(),
            "{} characters: {:#?}",
            name.len(),
            res
        );
    }
}

#[test]
fn test_names_that_are_empty_or_too_long_are_refused() {
    let project_id = create_project();
    for name in [String::new(), "S".repeat(201)] {
        let res = create(&project_id, &Uuid::new_v4(), &course(&name, "18:00"));
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "{} characters: {:#?}",
            name.len(),
            res
        );
    }
    assert_eq!(course_count(&project_id), 0);
}

#[test]
fn test_times_that_are_not_hh_mm_are_refused() {
    let project_id = create_project();
    for time in [
        "", "7:5", "24:00", "18:60", "18:00:00", "6 pm", "18.00", "-1:00", "ab:cd",
    ] {
        let res = create(&project_id, &Uuid::new_v4(), &course("Starter", time));
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "{time:?}: {:#?}",
            res
        );
    }
    assert_eq!(course_count(&project_id), 0);
}

#[test]
fn test_the_edges_of_the_day_are_valid_times() {
    let project_id = create_project();
    for time in ["00:00", "23:59"] {
        let res = create(&project_id, &Uuid::new_v4(), &course("Edge", time));
        assert!(res.status().is_success(), "{time}: {:#?}", res);
    }
}

#[test]
fn test_a_course_needs_both_name_and_time() {
    let project_id = create_project();
    for payload in [
        json!({ "name": "Starter" }),
        json!({ "time": "18:00" }),
        json!({}),
    ] {
        let res = create(&project_id, &Uuid::new_v4(), &payload);
        assert!(res.status().is_client_error(), "{payload}: {:#?}", res);
    }
    assert_eq!(course_count(&project_id), 0);
}
