//! Tests against a real PostgreSQL database for the parts that cannot be
//! observed through the HTTP API: whether deleting a project/team really
//! removes everything that belongs to it, and the garbage collector.
//!
//! `#[sqlx::test]` creates a fresh database per test (with the migrations
//! applied) from the server in `DATABASE_URL`. They are `#[ignore]`d so that a
//! plain `cargo test` works without a database; run them with
//! `DATABASE_URL=postgresql://... cargo test --bin tcc_api -- --ignored`.

use sqlx::PgPool;
use uuid::Uuid;

use crate::application::{design as design_app, project, team};
use crate::infrastructure::Database;
use crate::infrastructure::db::team::TeamRepository;

const OWNER: &str = "owner-1";

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn address(pool: &PgPool) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO address (id, address_text, latitude, longitude) VALUES ($1, 'x', 1, 1)",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    id
}

struct Seed {
    project: Uuid,
    teams: Vec<Uuid>,
    images: Vec<Uuid>,
}

/// Inserts a project that has every kind of dependent row.
async fn seed_project(pool: &PgPool, user: &str) -> Seed {
    let project = Uuid::new_v4();
    let end_addr = address(pool).await;
    let end_point = Uuid::new_v4();
    sqlx::query("INSERT INTO point (id, address, name, time) VALUES ($1, $2, 'end', '10:00')")
        .bind(end_point)
        .bind(end_addr)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO project (id, user_id, name, created, edited, occur, end_point)
         VALUES ($1, $2, 'p', now(), now(), now(), $3)",
    )
    .bind(project)
    .bind(user)
    .bind(end_point)
    .execute(pool)
    .await
    .unwrap();
    // no mail confirmation required: the tests that need it switch it on themselves
    sqlx::query(
        "INSERT INTO share (id, created, invite_text, require_email_verification)
         VALUES ($1, now(), 'hi', false)",
    )
    .bind(project)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO plan (id, data) VALUES ($1, '{\"hosting_list\":[]}'::jsonb)")
        .bind(project)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO course (id, project_id, name, time) VALUES ($1, $2, 'c', '12:00')")
        .bind(Uuid::new_v4())
        .bind(project)
        .execute(pool)
        .await
        .unwrap();

    let mut teams = Vec::new();
    for i in 0..2 {
        let team_id = Uuid::new_v4();
        let addr = address(pool).await;
        sqlx::query(
            "INSERT INTO team (id, project_id, name, created, edited, address, status, access_token,
                               verification_resend_count)
             VALUES ($1, $2, $3, now(), now(), $4, 'active', 'secret-token', 0)",
        )
        .bind(team_id)
        .bind(project)
        .bind(format!("t{i}"))
        .bind(addr)
        .execute(pool)
        .await
        .unwrap();
        // the main contact person holds the mail (and, in some tests, phone and diets)
        sqlx::query(
            "INSERT INTO person (id, team_id, is_primary, name, mail, created, edited)
             VALUES (gen_random_uuid(), $1, true, $2, 'a@b.c', now(), now())",
        )
        .bind(team_id)
        .bind(format!("t{i}"))
        .execute(pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO note (id, team_id, headline, content, created) VALUES ($1, $2, 'h', 'c', now())")
            .bind(Uuid::new_v4())
            .bind(team_id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO team_audit_log (id, team_id, actor_type, action, changes, created_at)
             VALUES ($1, $2, 'admin', 'created', '{}'::jsonb, now())",
        )
        .bind(Uuid::new_v4())
        .bind(team_id)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO email_outbox (team_id, recipient_email, email_type, context)
             VALUES ($1, 'a@b.c', 'invitation', '{\"access_token\":\"secret-token\"}'::jsonb)",
        )
        .bind(team_id)
        .execute(pool)
        .await
        .unwrap();
        teams.push(team_id);
    }

    // a design that references two uploaded images
    let design = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO design (id, project_id, name, ratio, doc, approx_bytes, is_active)
         VALUES ($1, $2, 'd', 1.0, '{}'::jsonb, 2, true)",
    )
    .bind(design)
    .bind(project)
    .execute(pool)
    .await
    .unwrap();
    let mut images = Vec::new();
    for _ in 0..2 {
        let image = insert_image(pool, &project, 0).await;
        sqlx::query(
            "INSERT INTO design_image_ref (design_id, project_id, image_id) VALUES ($1, $2, $3)",
        )
        .bind(design)
        .bind(project)
        .bind(image)
        .execute(pool)
        .await
        .unwrap();
        images.push(image);
    }
    Seed {
        project,
        teams,
        images,
    }
}

/// Inserts an image that is `age_hours` old and not referenced.
async fn insert_image(pool: &PgPool, project: &Uuid, age_hours: i32) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO design_image
            (project_id, id, content_type, width, height, bytes, sha256, source_sha256, data, created_at)
         VALUES ($1, $2, 'image/png', 1, 1, 3, repeat('a', 64), repeat('b', 64), '\\x010203',
                 now() - make_interval(hours => $3))",
    )
    .bind(project)
    .bind(id)
    .bind(age_hours)
    .execute(pool)
    .await
    .unwrap();
    id
}

const TABLES: &[&str] = &[
    "project",
    "share",
    "plan",
    "course",
    "team",
    "note",
    "address",
    "point",
    "design",
    "design_image",
    "design_image_ref",
    "team_audit_log",
    "email_outbox",
];

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn deleting_a_project_removes_everything_and_only_that(pool: PgPool) {
    let doomed = seed_project(&pool, OWNER).await;
    let _kept = seed_project(&pool, "owner-2").await;
    let mut before = Vec::new();
    for t in TABLES {
        before.push(count(&pool, t).await);
    }

    let mut db = Database { pool: pool.clone() };
    project::delete_project(&mut db, &doomed.project, OWNER)
        .await
        .expect("delete");

    // every table lost exactly the rows of the deleted project
    // (the kept project is an identical copy, so each count is halved)
    for (t, was) in TABLES.iter().zip(before) {
        assert_eq!(count(&pool, t).await, was / 2, "table {t}");
    }
    let leftover_images: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM design_image WHERE project_id = $1")
            .bind(doomed.project)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(leftover_images, 0);
    let leftover_mails: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM email_outbox WHERE team_id = ANY($1)")
            .bind(&doomed.teams)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(leftover_mails, 0);
    assert_eq!(doomed.images.len(), 2);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn deleting_a_project_of_another_user_changes_nothing(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let mut before = Vec::new();
    for t in TABLES {
        before.push(count(&pool, t).await);
    }
    let mut db = Database { pool: pool.clone() };
    let res = project::delete_project(&mut db, &seed.project, "somebody-else").await;
    assert!(res.is_err());
    for (t, was) in TABLES.iter().zip(before) {
        assert_eq!(count(&pool, t).await, was, "table {t}");
    }
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn deleting_a_team_removes_its_notes_address_and_mails(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let team_id = seed.teams[0];
    let addresses = count(&pool, "address").await;
    let mut db = Database { pool: pool.clone() };

    team::delete(&mut db, &seed.project, OWNER, &team_id)
        .await
        .expect("delete team");

    assert_eq!(count(&pool, "team").await, 1);
    assert_eq!(count(&pool, "note").await, 1);
    assert_eq!(count(&pool, "address").await, addresses - 1);
    assert_eq!(count(&pool, "email_outbox").await, 1);
    // by design the audit entries survive the deletion of a single team
    assert_eq!(count(&pool, "team_audit_log").await, 2);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn garbage_collection_deletes_only_old_orphans(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let old_orphan = insert_image(&pool, &seed.project, 25).await;
    let new_orphan = insert_image(&pool, &seed.project, 1).await;
    // an old image that a design still references must survive
    let old_but_referenced = seed.images[0];
    sqlx::query("UPDATE design_image SET created_at = now() - interval '48 hours' WHERE id = $1")
        .bind(old_but_referenced)
        .execute(&pool)
        .await
        .unwrap();
    let db = Database { pool: pool.clone() };
    let images = design_app::run_garbage_collection(&db).await.unwrap();
    assert_eq!(images, 1);

    let exists = |id: Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM design_image WHERE id = $1)",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert!(!exists(old_orphan).await);
    assert!(exists(new_orphan).await);
    assert!(exists(old_but_referenced).await);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn only_one_garbage_collector_works_at_a_time(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let orphan = insert_image(&pool, &seed.project, 30).await;

    // another instance holds the advisory lock
    let mut other = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(7270001)")
        .execute(&mut *other)
        .await
        .unwrap();

    let db = Database { pool: pool.clone() };
    assert_eq!(design_app::run_garbage_collection(&db).await.unwrap(), 0);
    other.commit().await.unwrap();
    assert_eq!(design_app::run_garbage_collection(&db).await.unwrap(), 1);
    let still: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM design_image WHERE id = $1)")
            .bind(orphan)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!still);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn a_referenced_image_cannot_be_deleted_and_refs_must_match_the_project(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    // referenced image: the database refuses (no ON DELETE action)
    let res = sqlx::query("DELETE FROM design_image WHERE id = $1")
        .bind(seed.images[0])
        .execute(&pool)
        .await;
    assert!(res.is_err());

    // a design of project A cannot reference an image of project B
    let other = seed_project(&pool, "owner-2").await;
    let design_a: Uuid = sqlx::query_scalar("SELECT id FROM design WHERE project_id = $1")
        .bind(seed.project)
        .fetch_one(&pool)
        .await
        .unwrap();
    let res = sqlx::query(
        "INSERT INTO design_image_ref (design_id, project_id, image_id) VALUES ($1, $2, $3)",
    )
    .bind(design_a)
    .bind(other.project)
    .bind(other.images[0])
    .execute(&pool)
    .await;
    assert!(res.is_err(), "ref must match design.project_id");
    let res = sqlx::query(
        "INSERT INTO design_image_ref (design_id, project_id, image_id) VALUES ($1, $2, $3)",
    )
    .bind(design_a)
    .bind(seed.project)
    .bind(other.images[0])
    .execute(&pool)
    .await;
    assert!(
        res.is_err(),
        "ref must point to an image of the same project"
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn only_one_active_design_per_project(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let res = sqlx::query(
        "INSERT INTO design (id, project_id, name, ratio, doc, approx_bytes, is_active)
         VALUES ($1, $2, 'second', 1.0, '{}'::jsonb, 2, true)",
    )
    .bind(Uuid::new_v4())
    .bind(seed.project)
    .execute(&pool)
    .await;
    assert!(res.is_err());
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn the_same_design_id_in_two_projects_is_independent(pool: PgPool) {
    let a = seed_project(&pool, OWNER).await;
    let b = seed_project(&pool, "owner-2").await;
    let id = Uuid::new_v4();
    for project in [a.project, b.project] {
        sqlx::query(
            "INSERT INTO design (id, project_id, name, ratio, doc, approx_bytes)
             VALUES ($1, $2, 'same id', 1.0, '{}'::jsonb, 2)",
        )
        .bind(id)
        .bind(project)
        .execute(&pool)
        .await
        .expect("a design id is only unique within its project");
    }
    // ... but not twice in the same project
    let res = sqlx::query(
        "INSERT INTO design (id, project_id, name, ratio, doc, approx_bytes)
         VALUES ($1, $2, 'again', 1.0, '{}'::jsonb, 2)",
    )
    .bind(id)
    .bind(a.project)
    .execute(&pool)
    .await;
    assert!(res.is_err());
}

// ---------------------------------------------------------------------------
// Privacy: retention job, redaction, erasure, export
// ---------------------------------------------------------------------------

use crate::application::{account, retention};
use crate::domain::retention::RetentionPolicy;

async fn age_project(pool: &PgPool, project: &Uuid, days: i32) {
    sqlx::query(
        "UPDATE project SET occur = now() - make_interval(days => $2),
                            edited = now() - make_interval(days => $2)
         WHERE id = $1",
    )
    .bind(project)
    .bind(days)
    .execute(pool)
    .await
    .unwrap();
}

async fn count_where(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn retention_deletes_participant_data_after_the_event_but_keeps_the_project(pool: PgPool) {
    let old = seed_project(&pool, OWNER).await;
    let recent = seed_project(&pool, "owner-2").await;
    age_project(&pool, &old.project, 40).await; // policy: 30 days

    let db = Database { pool: pool.clone() };
    let report = retention::run_once(&db, &RetentionPolicy::default())
        .await
        .map_err(|failure| failure.error)
        .expect("run");
    assert!(report.total() > 0);

    // the old project: no participant data left ...
    for table in ["team", "note", "team_audit_log", "email_outbox"] {
        let sql = match table {
            "team" => format!(
                "SELECT COUNT(*) FROM team WHERE project_id = '{}'",
                old.project
            ),
            _ => format!(
                "SELECT COUNT(*) FROM {table} WHERE team_id = ANY(ARRAY['{}','{}']::uuid[])",
                old.teams[0], old.teams[1]
            ),
        };
        assert_eq!(count_where(&pool, &sql).await, 0, "{table}");
    }
    assert_eq!(
        count_where(
            &pool,
            &format!("SELECT COUNT(*) FROM plan WHERE id = '{}'", old.project)
        )
        .await,
        0
    );
    assert_eq!(
        count_where(
            &pool,
            &format!("SELECT COUNT(*) FROM share WHERE id = '{}'", old.project)
        )
        .await,
        0
    );
    // ... and no orphaned addresses of the teams (start point address stays)
    // ... but the project itself (organiser data) is still there
    assert_eq!(
        count_where(
            &pool,
            &format!("SELECT COUNT(*) FROM project WHERE id = '{}'", old.project)
        )
        .await,
        1
    );
    // the recent project is untouched
    assert_eq!(
        count_where(
            &pool,
            &format!(
                "SELECT COUNT(*) FROM team WHERE project_id = '{}'",
                recent.project
            )
        )
        .await,
        2
    );
    // evidence without personal data
    assert!(count(&pool, "deletion_log").await > 0);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn retention_is_idempotent(pool: PgPool) {
    let old = seed_project(&pool, OWNER).await;
    age_project(&pool, &old.project, 40).await;
    let db = Database { pool: pool.clone() };
    let policy = RetentionPolicy::default();
    retention::run_once(&db, &policy)
        .await
        .map_err(|failure| failure.error)
        .unwrap();
    let second = retention::run_once(&db, &policy)
        .await
        .map_err(|failure| failure.error)
        .unwrap();
    assert_eq!(second.total(), 0);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn a_dry_run_reports_but_deletes_nothing(pool: PgPool) {
    let old = seed_project(&pool, OWNER).await;
    age_project(&pool, &old.project, 400).await; // due for both stages
    let teams = count(&pool, "team").await;
    let projects = count(&pool, "project").await;
    let mails = count(&pool, "email_outbox").await;

    let db = Database { pool: pool.clone() };
    let policy = RetentionPolicy {
        dry_run: true,
        ..RetentionPolicy::default()
    };
    let report = retention::run_once(&db, &policy)
        .await
        .map_err(|failure| failure.error)
        .unwrap();
    assert!(report.dry_run);
    assert!(
        report.total() > 0,
        "the dry run must report what it would delete"
    );

    assert_eq!(count(&pool, "team").await, teams);
    assert_eq!(count(&pool, "project").await, projects);
    assert_eq!(count(&pool, "email_outbox").await, mails);
    // the log says that it was only a dry run
    assert_eq!(
        count_where(
            &pool,
            "SELECT COUNT(*) FROM deletion_log WHERE reason <> 'retention_dry_run'"
        )
        .await,
        0
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn retention_deletes_whole_projects_after_a_year(pool: PgPool) {
    let old = seed_project(&pool, OWNER).await;
    let recent = seed_project(&pool, "owner-2").await;
    age_project(&pool, &old.project, 400).await;

    let db = Database { pool: pool.clone() };
    retention::run_once(&db, &RetentionPolicy::default())
        .await
        .map_err(|failure| failure.error)
        .unwrap();

    assert_eq!(
        count_where(
            &pool,
            &format!("SELECT COUNT(*) FROM project WHERE id = '{}'", old.project)
        )
        .await,
        0
    );
    assert_eq!(
        count_where(
            &pool,
            &format!(
                "SELECT COUNT(*) FROM design WHERE project_id = '{}'",
                old.project
            )
        )
        .await,
        0
    );
    assert_eq!(
        count_where(
            &pool,
            &format!(
                "SELECT COUNT(*) FROM project WHERE id = '{}'",
                recent.project
            )
        )
        .await,
        1
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn contact_data_of_canceled_teams_is_wiped_but_recent_cancellations_stay(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    // team 0 canceled 20 days ago (policy 14), team 1 canceled yesterday
    sqlx::query(
        "UPDATE team SET status = 'canceled', canceled_at = now() - interval '20 days',
                cancel_reason = 'sick' WHERE id = $1",
    )
    .bind(seed.teams[0])
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE person SET phone = '123', diets = 'vegan' WHERE team_id = $1")
        .bind(seed.teams[0])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE team SET status = 'canceled', canceled_at = now() - interval '1 day',
                cancel_reason = 'sick' WHERE id = $1",
    )
    .bind(seed.teams[1])
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE person SET phone = '456', diets = 'vegan' WHERE team_id = $1")
        .bind(seed.teams[1])
        .execute(&pool)
        .await
        .unwrap();
    // audit entry with values of the first team
    sqlx::query(
        "UPDATE team_audit_log SET action = 'updated',
            changes = '{\"changed_fields\":[[\"mail\",\"old@x.de\",\"new@x.de\"]]}'::jsonb
         WHERE team_id = $1",
    )
    .bind(seed.teams[0])
    .execute(&pool)
    .await
    .unwrap();

    let db = Database { pool: pool.clone() };
    retention::run_once(&db, &RetentionPolicy::default())
        .await
        .map_err(|failure| failure.error)
        .unwrap();

    // the persons of the long-canceled team are gone, its reason too
    let persons: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM person WHERE team_id = $1")
        .bind(seed.teams[0])
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(persons, 0);
    let reason: Option<String> = sqlx::query_scalar("SELECT cancel_reason FROM team WHERE id = $1")
        .bind(seed.teams[0])
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(reason.is_none());
    // the team row itself (name, so the organiser sees who canceled) stays
    assert_eq!(
        count_where(
            &pool,
            &format!("SELECT COUNT(*) FROM team WHERE id = '{}'", seed.teams[0])
        )
        .await,
        1
    );
    assert_eq!(
        count_where(
            &pool,
            &format!(
                "SELECT COUNT(*) FROM email_outbox WHERE team_id = '{}'",
                seed.teams[0]
            )
        )
        .await,
        0
    );
    let changes: String =
        sqlx::query_scalar("SELECT changes::text FROM team_audit_log WHERE team_id = $1")
            .bind(seed.teams[0])
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        !changes.contains("x.de"),
        "values must be redacted: {changes}"
    );
    assert!(changes.contains("mail"), "the field name stays: {changes}");

    // the recent cancellation is untouched
    let kept: Option<String> = sqlx::query_scalar("SELECT phone FROM person WHERE team_id = $1")
        .bind(seed.teams[1])
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kept.as_deref(), Some("456"));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn old_mails_are_deleted_by_status_and_age(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    sqlx::query("DELETE FROM email_outbox")
        .execute(&pool)
        .await
        .unwrap();
    let rows = [
        ("sent", 20, true),   // sent 20 days ago -> deleted (14)
        ("sent", 2, false),   // sent 2 days ago -> kept
        ("failed", 40, true), // failed 40 days ago -> deleted (30)
        ("failed", 5, false),
        ("pending", 9, true), // stuck 9 days -> deleted (7)
        ("pending", 1, false),
    ];
    for (status, age_days, _) in rows {
        sqlx::query(
            "INSERT INTO email_outbox (team_id, recipient_email, email_type, context, status,
                                       created_at, sent_at)
             VALUES ($1, 'a@b.c', 'invitation', '{}'::jsonb, $2::email_status,
                     now() - make_interval(days => $3),
                     CASE WHEN $2 = 'sent' THEN now() - make_interval(days => $3) END)",
        )
        .bind(seed.teams[0])
        .bind(status)
        .bind(age_days)
        .execute(&pool)
        .await
        .unwrap();
    }
    let db = Database { pool: pool.clone() };
    // keep the project itself out of the other stages
    retention::run_once(&db, &RetentionPolicy::default())
        .await
        .map_err(|failure| failure.error)
        .unwrap();
    assert_eq!(count(&pool, "email_outbox").await, 3);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn deleting_a_team_redacts_the_values_in_its_audit_entries(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let team_id = seed.teams[0];
    sqlx::query(
        "UPDATE team_audit_log SET action = 'updated',
            changes = '{\"changed_fields\":[[\"phone\",\"0151-111\",\"0151-222\"]]}'::jsonb
         WHERE team_id = $1",
    )
    .bind(team_id)
    .execute(&pool)
    .await
    .unwrap();

    let mut db = Database { pool: pool.clone() };
    team::delete(&mut db, &seed.project, OWNER, &team_id)
        .await
        .unwrap();

    let changes: String =
        sqlx::query_scalar("SELECT changes::text FROM team_audit_log WHERE team_id = $1")
            .bind(team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!changes.contains("0151"), "{changes}");
    assert!(changes.contains("phone"));
}

fn secret_hash(secret: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(secret.as_bytes()))
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn the_mail_is_confirmed_with_token_and_secret_and_only_once(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let team_id = seed.teams[0];
    sqlx::query("UPDATE team SET verify_secret_hash = $1 WHERE id = $2")
        .bind(secret_hash("the-secret"))
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    let mut db = Database { pool: pool.clone() };
    let verified = || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT email_verified_at IS NOT NULL FROM team WHERE id = $1",
        )
        .bind(team_id)
        .fetch_one(&pool)
        .await
        .unwrap()
    };

    // the team link alone (token without the secret of the mail) confirms nothing
    assert!(
        team::verify_email(&mut db, &seed.project, &team_id, "secret-token", "guess")
            .await
            .is_err()
    );
    assert!(!verified().await);
    // a wrong token does not either, even with the right secret
    assert!(
        team::verify_email(&mut db, &seed.project, &team_id, "wrong", "the-secret")
            .await
            .is_err()
    );
    assert!(!verified().await);

    // the right pair confirms, and the secret is gone afterwards
    team::verify_email(
        &mut db,
        &seed.project,
        &team_id,
        "secret-token",
        "the-secret",
    )
    .await
    .expect("verify");
    assert!(verified().await);
    let hash: Option<String> =
        sqlx::query_scalar("SELECT verify_secret_hash FROM team WHERE id = $1")
            .bind(team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(hash.is_none());
    // and it shows up in the history
    let entries: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM team_audit_log WHERE team_id = $1 AND action = 'email_verified'",
    )
    .bind(team_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(entries, 1);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn a_replaced_secret_stops_working(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let team_id = seed.teams[0];
    let mut db = Database { pool: pool.clone() };
    // the organiser sends the invitation again: the old link is dead
    sqlx::query("UPDATE team SET verify_secret_hash = $1 WHERE id = $2")
        .bind(secret_hash("old"))
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE team SET verify_secret_hash = $1 WHERE id = $2")
        .bind(secret_hash("new"))
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        team::verify_email(&mut db, &seed.project, &team_id, "secret-token", "old")
            .await
            .is_err()
    );
    team::verify_email(&mut db, &seed.project, &team_id, "secret-token", "new")
        .await
        .expect("the newest secret works");
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn canceling_deletes_all_personal_data_and_frees_the_place(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let team_id = seed.teams[0];
    sqlx::query("UPDATE team SET members = 4, created_by_user = 'keycloak-user' WHERE id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE person SET diets = 'vegan', phone = '0151',
             diets_consent_at = now(), diets_consent_version = 'v1' WHERE team_id = $1",
    )
    .bind(team_id)
    .execute(&pool)
    .await
    .unwrap();
    // and a second person of the team (a member with an own key)
    sqlx::query(
        "INSERT INTO person (id, team_id, is_primary, name, mail, diets, access_token, created, edited)
         VALUES (gen_random_uuid(), $1, false, 'member', 'm@x.de', 'nuts', 'member-key', now(), now())",
    )
    .bind(team_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE address SET address_text = 'Hauptstr. 1', latitude = 50, longitude = 8 WHERE id = (SELECT address FROM team WHERE id = $1)")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    // the organiser has a note on the team, and the team has an earlier audit entry with values
    sqlx::query("INSERT INTO note (id, team_id, headline, content, created) VALUES (gen_random_uuid(), $1, 'Hinweis', 'kommt später', now())")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO team_audit_log (id, team_id, actor_type, action, changes, created_at)
         VALUES (gen_random_uuid(), $1, 'participant', 'updated',
                 '{\"changed_fields\": [[\"phone\", \"0150\", \"0151\"]]}'::jsonb, now())",
    )
    .bind(team_id)
    .execute(&pool)
    .await
    .unwrap();
    let mut db = Database { pool: pool.clone() };

    assert_eq!(
        TeamRepository
            .count_not_canceled_for_project(&pool, &seed.project)
            .await
            .unwrap(),
        2
    );
    team::cancel_by_token(&mut db, "secret-token", &seed.project, &team_id)
        .await
        .expect("cancel");

    // every personal detail is gone ...
    let (members, address, status): (Option<i32>, String, String) = sqlx::query_as(
        "SELECT t.members, a.address_text, t.status::text
         FROM team t JOIN address a ON a.id = t.address WHERE t.id = $1",
    )
    .bind(team_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "canceled");
    assert!(members.is_none());
    assert_eq!(address, "");
    // ... all persons of the team (the main contact and the member) are deleted
    let persons: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM person WHERE team_id = $1")
        .bind(team_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(persons, 0);
    let (name, reason, created_by, canceled_at): (
        String,
        Option<String>,
        Option<String>,
        Option<chrono::DateTime<chrono::Utc>>,
    ) = sqlx::query_as(
        "SELECT name, cancel_reason, created_by_user, canceled_at FROM team WHERE id = $1",
    )
    .bind(team_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(reason.is_none() && created_by.is_none());
    // ... what the organiser keeps: the team name, the fact that it canceled, and his notes
    assert_eq!(name, "t0");
    assert!(canceled_at.is_some());
    let notes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM note WHERE team_id = $1")
        .bind(team_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    // the seed's note and the one added above
    assert_eq!(notes, 2);
    // the values in the earlier audit entries are anonymised, the entry itself stays
    let changes: serde_json::Value = sqlx::query_scalar(
        "SELECT changes FROM team_audit_log WHERE team_id = $1 AND action = 'updated'",
    )
    .bind(team_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!changes.to_string().contains("0150"), "{changes}");
    assert!(!changes.to_string().contains("0151"), "{changes}");
    let canceled_entries: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM team_audit_log WHERE team_id = $1 AND action = 'canceled'",
    )
    .bind(team_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(canceled_entries, 1);
    // the place counts for the registration limit again
    assert_eq!(
        TeamRepository
            .count_not_canceled_for_project(&pool, &seed.project)
            .await
            .unwrap(),
        1
    );
    // canceling again is harmless
    team::cancel_by_token(&mut db, "secret-token", &seed.project, &team_id)
        .await
        .expect("cancel twice");
    // the organiser confirms: now the team is deleted for good
    team::delete(&mut db, &seed.project, OWNER, &team_id)
        .await
        .expect("delete");
    assert_eq!(
        count_where(
            &pool,
            &format!("SELECT COUNT(*) FROM team WHERE id = '{team_id}'")
        )
        .await,
        0
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn an_unconfirmed_address_does_not_lock_the_team(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let team_id = seed.teams[0];
    // the organiser wants confirmed addresses, this team has not confirmed its one
    sqlx::query("UPDATE share SET require_email_verification = true, required_fields = '{mail}', allowed_fields = '{mail,phone,members,diets}' WHERE id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();
    let mut db = Database { pool: pool.clone() };
    let mut team = team::get_by_token(&db, &seed.project, &team_id, "secret-token")
        .await
        .expect("team");
    assert!(team.email_verified_at.is_none());

    // a wrong address must be correctable: the team can change its details ...
    team.name = "Renamed".into();
    team.mail = Some("right@example.org".into());
    team::update_by_token(&mut db, "secret-token", &team)
        .await
        .expect("update while unconfirmed");
    // ... the new address is unconfirmed and got its own invitation ...
    let invitations: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM email_outbox WHERE team_id = $1 AND email_type = 'invitation' AND recipient_email = 'right@example.org'",
    )
    .bind(team_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(invitations, 1);
    // ... and it can cancel
    team::cancel_by_token(&mut db, "secret-token", &seed.project, &team_id)
        .await
        .expect("cancel");
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn without_an_active_design_teams_get_no_plan_and_no_route_mails(pool: PgPool) {
    use crate::application::{plan, route_mail};
    let seed = seed_project(&pool, OWNER).await;
    let team_id = seed.teams[0];
    let db = Database { pool: pool.clone() };
    let mut db_mut = Database { pool: pool.clone() };

    // the seed has an active design: the plan is available (the seeded plan is empty but valid)
    assert!(
        plan::get_team_plan_by_id(&db, &seed.project, &team_id, None, Some("secret-token"))
            .await
            .is_ok()
    );

    // the organiser takes the design away
    sqlx::query("UPDATE design SET is_active = false WHERE project_id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();

    // the team can not open its plan any more (the check is on the server, not only in the page)
    let plan =
        plan::get_team_plan_by_id(&db, &seed.project, &team_id, None, Some("secret-token")).await;
    assert!(plan.is_err(), "a team must not get a plan without a design");
    // route mails can not be sent either
    let sent =
        route_mail::trigger_route_mails(&mut db_mut, &seed.project, OWNER, &vec![team_id]).await;
    assert!(sent.is_err());
    assert_eq!(
        count_where(&pool, &format!("SELECT COUNT(*) FROM email_outbox WHERE team_id = '{team_id}' AND email_type = 'route_update'")).await,
        0
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn account_export_contains_only_own_data_and_erase_removes_only_own_projects(pool: PgPool) {
    let mine = seed_project(&pool, OWNER).await;
    let other = seed_project(&pool, "owner-2").await;
    let db = Database { pool: pool.clone() };

    let export = account::export(&db, OWNER).await.expect("export");
    assert_eq!(export.len(), 1);
    assert_eq!(export[0].project.id, mine.project);
    assert_eq!(export[0].teams.len(), 2);
    assert!(export[0].teams.iter().all(|t| t.notes.len() == 1));

    let mut db = db;
    let deleted = account::erase(&mut db, OWNER).await.expect("erase");
    assert_eq!(deleted, 1);
    assert_eq!(
        count_where(
            &pool,
            &format!("SELECT COUNT(*) FROM project WHERE id = '{}'", mine.project)
        )
        .await,
        0
    );
    assert_eq!(
        count_where(
            &pool,
            &format!(
                "SELECT COUNT(*) FROM project WHERE id = '{}'",
                other.project
            )
        )
        .await,
        1
    );
    // repeating is harmless
    assert_eq!(account::erase(&mut db, OWNER).await.unwrap(), 0);
}

// ---------------------------------------------------------------------------
// Mail context (what the worker renders)
// ---------------------------------------------------------------------------

use crate::application::mail::{
    context::{ContextError, MailSettings, build_context},
    templates::EmailLanguage,
};
use crate::domain::mail::{EmailOutbox, EmailStatus, EmailType};

fn mail_settings() -> MailSettings {
    MailSettings {
        team_deeplink_base_url: "https://app.example.org".into(),
        provider_line: Some("Max Muster, Musterstraße 1, 12345 Musterstadt".into()),
        admin_team_link_base_url: "https://app.example.org/admin".into(),
        default_language: EmailLanguage::De,
    }
}

fn outbox_row(
    team_id: Option<Uuid>,
    email_type: EmailType,
    context: serde_json::Value,
) -> EmailOutbox {
    EmailOutbox {
        id: Uuid::new_v4(),
        team_id,
        recipient_email: "x@y.z".into(),
        email_type,
        context,
        status: EmailStatus::Pending,
        attempts: 1,
        last_error: None,
        next_attempt_at: chrono::Utc::now(),
        created_at: chrono::Utc::now(),
        sent_at: None,
    }
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn the_route_mail_lists_course_time_and_role_but_no_address_of_another_team(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let (host, guest) = (seed.teams[0], seed.teams[1]);
    let course: Uuid = sqlx::query_scalar("SELECT id FROM course WHERE project_id = $1")
        .bind(seed.project)
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE address SET address_text = 'Hasengasse 5' WHERE id = (SELECT address FROM team WHERE id = $1)")
        .bind(host)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE plan SET data = $2 WHERE id = $1")
        .bind(seed.project)
        .bind(serde_json::json!({"hosting_list": [
            {"id": Uuid::new_v4(), "name": course, "host": host, "guest_list": [guest]}
        ]}))
        .execute(&pool)
        .await
        .unwrap();

    let db = Database { pool: pool.clone() };
    let row = outbox_row(
        Some(guest),
        EmailType::RouteUpdate,
        serde_json::json!({"team_name": "G", "project_name": "P", "is_update": true}),
    );
    let ctx = build_context(&db, &mail_settings(), &row)
        .await
        .ok()
        .expect("context");

    let stops = ctx["stops"].as_array().unwrap();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0]["is_guest"], true);
    assert_eq!(stops[0]["is_host"], false);
    assert_eq!(stops[0]["course_time"], "12:00");
    // neither the address nor the name of the other team is in the mail
    assert!(stops[0].get("address_text").is_none());
    assert!(stops[0].get("host_team_name").is_none());
    assert!(!ctx.to_string().contains("Hasengasse"));
    // and the mail says that it is an update
    assert_eq!(ctx["is_update"], true);
    // the link carries project and team in the path and the secret only in the fragment
    let link = ctx["deeplink_url"].as_str().unwrap();
    assert!(link.starts_with("https://app.example.org/project/"));
    assert!(link.ends_with("#token=secret-token"));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn a_mail_for_a_deleted_team_is_reported_as_gone_not_as_an_error(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let db = Database { pool: pool.clone() };
    let row = outbox_row(
        Some(Uuid::new_v4()), // a team that does not exist
        EmailType::Invitation,
        serde_json::json!({
            "team_name": "T", "project_name": "P", "access_token": "x",
            "require_email_verification": false
        }),
    );
    match build_context(&db, &mail_settings(), &row).await {
        Err(ContextError::Gone) => {}
        other => panic!("expected Gone, got {other:?}"),
    }
    // an old row without project_id is still resolved through its team
    let row = outbox_row(
        Some(seed.teams[0]),
        EmailType::Invitation,
        serde_json::json!({
            "team_name": "T", "project_name": "P", "access_token": "tok",
            "require_email_verification": true
        }),
    );
    let ctx = build_context(&db, &mail_settings(), &row)
        .await
        .ok()
        .expect("context");
    assert_eq!(ctx["requires_verification"], true);
    assert!(
        ctx["deeplink_url"]
            .as_str()
            .unwrap()
            .contains(&seed.project.to_string())
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn broken_queued_data_is_a_permanent_error(pool: PgPool) {
    let db = Database { pool };
    let row = outbox_row(
        Some(Uuid::new_v4()),
        EmailType::Invitation,
        serde_json::json!({"nonsense": 1}),
    );
    match build_context(&db, &mail_settings(), &row).await {
        Err(ContextError::Invalid(_)) => {}
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn invitation_mails_are_counted_per_address_case_insensitively_within_the_window(
    pool: PgPool,
) {
    use crate::infrastructure::db::EmailOutboxRepository;
    let seed = seed_project(&pool, OWNER).await;
    sqlx::query("DELETE FROM email_outbox")
        .execute(&pool)
        .await
        .unwrap();
    for (mail, kind, age_hours) in [
        ("Victim@Example.org", "invitation", 0),
        ("victim@example.org", "invitation", 0),
        ("victim@example.org", "invitation", 3), // outside the one hour window
        ("victim@example.org", "route_update", 0), // other mail type
        ("other@example.org", "invitation", 0),
    ] {
        sqlx::query(
            "INSERT INTO email_outbox (team_id, recipient_email, email_type, context, created_at)
             VALUES ($1, $2, $3::email_type, '{}'::jsonb, now() - make_interval(hours => $4))",
        )
        .bind(seed.teams[0])
        .bind(mail)
        .bind(kind)
        .bind(age_hours)
        .execute(&pool)
        .await
        .unwrap();
    }
    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    let n = EmailOutboxRepository
        .count_recent_invitations(&pool, "VICTIM@example.org", &since)
        .await
        .unwrap();
    assert_eq!(n, 2);
}

async fn insert_project(pool: &PgPool, user: &str) -> Uuid {
    let project = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO project (id, user_id, name, created, edited, occur)
         VALUES ($1, $2, 'p', now(), now(), now())",
    )
    .bind(project)
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    project
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn a_project_has_at_most_three_courses(pool: PgPool) {
    use crate::application::course;
    use crate::domain::Course;

    let project = insert_project(&pool, OWNER).await;
    let mut db = Database { pool: pool.clone() };
    let new_course = |name: &str, time: &str| Course {
        id: Uuid::new_v4(),
        project_id: project,
        name: name.to_string(),
        time: time.to_string(),
    };

    for (name, time) in [
        ("Starter", "18:00"),
        ("Main", "20:00"),
        ("Dessert", "22:00"),
    ] {
        course::create(&mut db, OWNER, &new_course(name, time))
            .await
            .expect("the first three courses are accepted");
    }
    let fourth = course::create(&mut db, OWNER, &new_course("Cheese", "23:00")).await;
    assert!(
        matches!(fourth, Err(crate::error::AppError::CourseLimitReached(_))),
        "a fourth course must be refused"
    );
    assert_eq!(count(&pool, "course").await, 3);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn the_share_config_keeps_its_language_and_defaults_to_english(pool: PgPool) {
    use crate::domain::team::{ShareLanguage, ShareTeamConfig};
    use crate::infrastructure::db::sharing::ShareRepository;

    let project = insert_project(&pool, OWNER).await;

    // A row without the column (any older insert) is English.
    sqlx::query("INSERT INTO share (id, created, invite_text) VALUES ($1, now(), 'hi')")
        .bind(project)
        .execute(&pool)
        .await
        .unwrap();
    let stored = ShareRepository.select(&pool, &project).await.unwrap();
    assert_eq!(stored.default_language, ShareLanguage::En);

    let config = ShareTeamConfig {
        invite_text: "Hallo".to_string(),
        default_language: ShareLanguage::De,
        require_email_verification: false,
        default_needs_check: false,
        allowed_fields: Vec::new(),
        required_fields: Vec::new(),
        max_teams: None,
        registration_deadline: None,
        edit_deadline: None,
        review_trigger_fields: Vec::new(),
        notify_admin_on_review: false,
        notify_admin_on_create: false,
        notify_admin_on_cancel: false,
        organizer_name: "Organiser".to_string(),
        organizer_email: "organiser@example.org".to_string(),
        organizer_address: None,
        require_adult: true,
        created: chrono::Utc::now(),
    };
    ShareRepository
        .upsert(&pool, &project, &config)
        .await
        .unwrap();
    let stored = ShareRepository.select(&pool, &project).await.unwrap();
    assert_eq!(stored.default_language, ShareLanguage::De);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn the_projects_have_no_start_point_any_more(pool: PgPool) {
    let has_column: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.columns
                        WHERE table_name = 'project' AND column_name = 'start_point')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!has_column);
}

// ---------------------------------------------------------------------------
// Consent, release of the plan, terms of use, retention limit, outbox
// ---------------------------------------------------------------------------

use crate::domain::team::{Team, TeamStatus};

/// A new guest registration for the seeded project, as the registration page would send it.
async fn new_guest(db: &Database, seed: &Seed) -> Team {
    let mut team = team::get_by_token(db, &seed.project, &seed.teams[0], "secret-token")
        .await
        .unwrap();
    team.id = Uuid::new_v4();
    team.address.id = Uuid::new_v4();
    team.access_token = "guest-token".to_string();
    team.mail = None;
    team.phone = None;
    team.members = None;
    team.diets = None;
    team.diets_consent_at = None;
    team.diets_consent_version = None;
    team.adult_confirmed_at = Some(chrono::Utc::now());
    team.status = TeamStatus::Active;
    team
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn dietary_information_is_only_stored_with_a_consent_record(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    sqlx::query("UPDATE share SET allowed_fields = ARRAY['diets']::required_field[] WHERE id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();
    let db = Database { pool: pool.clone() };

    // without the consent the server refuses the diets
    let mut guest = new_guest(&db, &seed).await;
    guest.diets = Some("Nussallergie".to_string());
    assert!(team::create(&db, None, &guest).await.is_err());

    // with the consent version it is stored, with the time set by the server
    guest.diets_consent_version = Some("2026-11-27".to_string());
    team::create(&db, None, &guest).await.expect("create");
    let (diets, at, version): (Option<String>, Option<chrono::DateTime<chrono::Utc>>, Option<String>) =
        sqlx::query_as("SELECT diets, diets_consent_at, diets_consent_version FROM person WHERE team_id = $1 AND is_primary")
            .bind(guest.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(diets.as_deref(), Some("Nussallergie"));
    assert!(at.is_some());
    assert_eq!(version.as_deref(), Some("2026-11-27"));

    // an unchanged update keeps the record, a changed value needs a new consent
    let mut mut_db = Database { pool: pool.clone() };
    let mut same = team::get_by_token(&db, &seed.project, &guest.id, "guest-token")
        .await
        .unwrap();
    same.diets_consent_version = None;
    team::update_by_token(&mut mut_db, "guest-token", &same)
        .await
        .expect("unchanged");
    let mut changed = same.clone();
    changed.diets = Some("Nuss- und Milchallergie".to_string());
    assert!(
        team::update_by_token(&mut mut_db, "guest-token", &changed)
            .await
            .is_err()
    );
    changed.diets_consent_version = Some("2026-11-27".to_string());
    team::update_by_token(&mut mut_db, "guest-token", &changed)
        .await
        .expect("changed");

    // the audit log says THAT the diets changed, never WHAT they were
    let audit: String = sqlx::query_scalar(
        "SELECT COALESCE(string_agg(changes::text, ' '), '') FROM team_audit_log WHERE team_id = $1",
    )
    .bind(guest.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(audit.contains("diets"), "{audit}");
    assert!(!audit.contains("allergie"), "{audit}");
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn the_consent_can_be_withdrawn_after_the_edit_deadline(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    sqlx::query("UPDATE share SET allowed_fields = ARRAY['diets']::required_field[] WHERE id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();
    let db = Database { pool: pool.clone() };
    let mut mut_db = Database { pool: pool.clone() };
    let mut guest = new_guest(&db, &seed).await;
    guest.diets = Some("vegan".to_string());
    guest.diets_consent_version = Some("2026-11-27".to_string());
    team::create(&db, None, &guest).await.expect("create");

    sqlx::query("UPDATE share SET edit_deadline = now() - interval '1 day' WHERE id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();

    // changing something else is locked ...
    let mut rename = team::get_by_token(&db, &seed.project, &guest.id, "guest-token")
        .await
        .unwrap();
    rename.name = "other".to_string();
    assert!(
        team::update_by_token(&mut mut_db, "guest-token", &rename)
            .await
            .is_err()
    );

    // ... but deleting the dietary information (the withdrawal) always works
    let mut withdraw = team::get_by_token(&db, &seed.project, &guest.id, "guest-token")
        .await
        .unwrap();
    withdraw.diets = None;
    team::update_by_token(&mut mut_db, "guest-token", &withdraw)
        .await
        .expect("withdraw");
    let (diets, at): (Option<String>, Option<chrono::DateTime<chrono::Utc>>) = sqlx::query_as(
        "SELECT diets, diets_consent_at FROM person WHERE team_id = $1 AND is_primary",
    )
    .bind(guest.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(diets.is_none() && at.is_none());

    // and so does canceling (= deleting all personal data)
    team::cancel_by_token(&mut mut_db, "guest-token", &seed.project, &guest.id)
        .await
        .expect("cancel after the deadline");
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn the_age_condition_has_to_be_confirmed_when_the_organiser_asks_for_it(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let db = Database { pool: pool.clone() };

    let mut guest = new_guest(&db, &seed).await;
    guest.adult_confirmed_at = None;
    assert!(team::create(&db, None, &guest).await.is_err());

    guest.adult_confirmed_at = Some(chrono::Utc::now());
    team::create(&db, None, &guest).await.expect("confirmed");
    let at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT adult_confirmed_at FROM team WHERE id = $1")
            .bind(guest.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(at.is_some());

    // no age condition: nothing is asked and nothing is stored
    sqlx::query("UPDATE share SET require_adult = false WHERE id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();
    let mut other = new_guest(&db, &seed).await;
    other.access_token = "other-token".to_string();
    other.adult_confirmed_at = None;
    team::create(&db, None, &other).await.expect("no condition");
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn a_team_that_is_not_released_gets_no_plan(pool: PgPool) {
    use crate::application::plan;
    let seed = seed_project(&pool, OWNER).await;
    let team_id = seed.teams[0];
    let db = Database { pool: pool.clone() };
    let token = Some("secret-token");

    // released: the plan is there
    assert!(
        plan::get_team_plan_by_id(&db, &seed.project, &team_id, None, token)
            .await
            .is_ok()
    );

    // in review: no plan data of other teams
    sqlx::query("UPDATE team SET status = 'review' WHERE id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    let held = plan::get_team_plan_by_id(&db, &seed.project, &team_id, None, token).await;
    assert!(matches!(held, Err(crate::error::AppError::TeamNotReleased)));
    // the organiser's own preview is not held back
    assert!(
        plan::get_team_plan_by_id(&db, &seed.project, &team_id, Some(OWNER), None)
            .await
            .is_ok()
    );

    // active, but the mail is not confirmed although the organiser requires it
    sqlx::query("UPDATE team SET status = 'active' WHERE id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE share SET require_email_verification = true WHERE id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();
    let held = plan::get_team_plan_by_id(&db, &seed.project, &team_id, None, token).await;
    assert!(matches!(held, Err(crate::error::AppError::TeamNotReleased)));

    // confirmed: released
    sqlx::query("UPDATE team SET email_verified_at = now() WHERE id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        plan::get_team_plan_by_id(&db, &seed.project, &team_id, None, token)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn a_project_needs_the_accepted_terms_of_use(pool: PgPool) {
    use crate::application::account;
    let mut db = Database { pool: pool.clone() };
    let meta = |id: Uuid| project::ProjectMeta {
        id,
        user_id: "new-organiser".to_string(),
        name: "p".to_string(),
        created: chrono::Utc::now(),
        edited: chrono::Utc::now(),
        occur: chrono::Utc::now(),
        admin_notification_email: Some("a@b.c".to_string()),
    };

    let refused = project::create_project(&mut db, meta(Uuid::new_v4())).await;
    assert!(matches!(
        refused,
        Err(crate::error::AppError::TermsNotAccepted)
    ));

    // an old or invented version can not be accepted, the current one can
    assert!(
        account::accept_terms(&db, "new-organiser", "1999-01-01")
            .await
            .is_err()
    );
    account::accept_terms(&db, "new-organiser", account::TERMS_VERSION)
        .await
        .expect("accept");
    account::accept_terms(&db, "new-organiser", account::TERMS_VERSION)
        .await
        .expect("again");
    project::create_project(&mut db, meta(Uuid::new_v4()))
        .await
        .expect("create");

    // the acceptance goes with the account
    account::erase(&mut db, "new-organiser").await.unwrap();
    assert!(!account::terms_accepted(&db, "new-organiser").await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn participant_data_has_a_maximum_age_whatever_the_event_date_says(pool: PgPool) {
    let seed = seed_project(&pool, OWNER).await;
    let db = Database { pool: pool.clone() };
    let policy = RetentionPolicy::default();
    // the organiser moved the event far into the future ...
    sqlx::query("UPDATE project SET occur = now() + interval '3 years' WHERE id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();
    // ... but the teams registered a long time ago
    sqlx::query("UPDATE team SET created = now() - interval '500 days' WHERE project_id = $1")
        .bind(seed.project)
        .execute(&pool)
        .await
        .unwrap();

    retention::run_once(&db, &policy).await.expect("retention");
    assert_eq!(
        count_where(
            &pool,
            &format!(
                "SELECT COUNT(*) FROM team WHERE project_id = '{}'",
                seed.project
            )
        )
        .await,
        0
    );
    // the project of the organiser stays
    assert_eq!(
        count_where(
            &pool,
            &format!("SELECT COUNT(*) FROM project WHERE id = '{}'", seed.project)
        )
        .await,
        1
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs DATABASE_URL"]
async fn a_sent_mail_keeps_neither_the_team_token_nor_the_secret(pool: PgPool) {
    use crate::infrastructure::db::email_outbox::EmailOutboxRepository;
    let seed = seed_project(&pool, OWNER).await;
    sqlx::query("DELETE FROM email_outbox")
        .execute(&pool)
        .await
        .unwrap();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO email_outbox (team_id, recipient_email, email_type, context)
         VALUES ($1, 'a@b.c', 'invitation',
                 '{\"team_name\":\"t\",\"access_token\":\"secret-token\",\"verify_secret\":\"sec\"}'::jsonb)
         RETURNING id",
    )
    .bind(seed.teams[0])
    .fetch_one(&pool)
    .await
    .unwrap();
    EmailOutboxRepository
        .complete_success(&pool, &id, &chrono::Utc::now())
        .await
        .unwrap();
    let context: serde_json::Value =
        sqlx::query_scalar("SELECT context FROM email_outbox WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!context.to_string().contains("secret-token"));
    assert!(!context.to_string().contains("verify_secret"));
    assert_eq!(context["team_name"], "t");
}

#[test]
fn diets_can_not_be_required_and_the_organiser_must_be_named() {
    use crate::domain::team::{RequiredField, ShareLanguage, ShareTeamConfig};
    let mut config = ShareTeamConfig {
        invite_text: "x".into(),
        default_language: ShareLanguage::default(),
        require_email_verification: false,
        default_needs_check: false,
        allowed_fields: vec![RequiredField::Diets],
        required_fields: vec![],
        max_teams: None,
        registration_deadline: None,
        edit_deadline: None,
        review_trigger_fields: vec![],
        notify_admin_on_review: false,
        notify_admin_on_create: false,
        notify_admin_on_cancel: false,
        organizer_name: "Organiser".into(),
        organizer_email: "o@example.org".into(),
        organizer_address: None,
        require_adult: true,
        created: chrono::Utc::now(),
    };
    assert!(config.check_consistency().is_ok());
    config.required_fields = vec![RequiredField::Diets];
    assert!(config.check_consistency().is_err());
}

// ---------------------------------------------------------------------------
// Persons of a team: who may see and change what
// ---------------------------------------------------------------------------

mod persons {
    use super::*;
    use crate::application::person::{self, Actor, NewPerson, PersonChange};
    use crate::error::AppError;

    const KEY: &str = "secret-token"; // the team key of the seeded teams

    fn new_member(name: &str, mail: Option<&str>, phone: Option<&str>) -> NewPerson {
        NewPerson {
            name: name.to_string(),
            mail: mail.map(str::to_string),
            phone: phone.map(str::to_string),
        }
    }

    fn change(name: &str, diets: Option<&str>, version: Option<&str>) -> PersonChange {
        PersonChange {
            name: name.to_string(),
            mail: None,
            phone: None,
            diets: diets.map(str::to_string),
            diets_consent_version: version.map(str::to_string),
        }
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "needs DATABASE_URL"]
    async fn a_member_enters_their_own_health_data_and_the_main_contact_never_sees_it(
        pool: PgPool,
    ) {
        let seed = seed_project(&pool, OWNER).await;
        let db = Database { pool: pool.clone() };
        let team = Actor::Team(KEY.to_string());
        let team_id = seed.teams[0];

        // The main contact adds a member (an invitation with the member's own key goes out).
        let member = person::create_member(
            &db,
            team.clone(),
            &seed.project,
            &team_id,
            new_member(" Anna ", Some("anna@example.org"), Some("0151")),
        )
        .await
        .unwrap();
        assert_eq!(member.person.name, "Anna");
        assert!(!member.person.is_primary);
        let key = member
            .person
            .access_token
            .clone()
            .expect("the main contact can pass the link on");
        assert_eq!(
            count_where(
                &pool,
                "SELECT COUNT(*) FROM email_outbox WHERE email_type = 'person_invitation'"
            )
            .await,
            1
        );

        // The main contact can not enter health data for the member ...
        let refused = person::update(
            &db,
            team.clone(),
            &seed.project,
            &team_id,
            &member.person.id,
            change("Anna", Some("nuts"), Some("v1")),
        )
        .await;
        assert!(
            matches!(refused, Err(AppError::Forbidden(_))),
            "{refused:?}"
        );

        // ... the member can, with the own consent, but not without it.
        let own = Actor::Person(key.clone());
        let no_consent = person::update(
            &db,
            own.clone(),
            &seed.project,
            &team_id,
            &member.person.id,
            change("Anna", Some("nuts"), None),
        )
        .await;
        assert!(no_consent.is_err());
        let saved = person::update(
            &db,
            own.clone(),
            &seed.project,
            &team_id,
            &member.person.id,
            change("Anna", Some("nuts"), Some("v1")),
        )
        .await
        .unwrap();
        assert_eq!(saved.person.diets.as_deref(), Some("nuts"));
        assert!(saved.consented && saved.person.diets_consent_at.is_some());
        assert!(
            saved.person.access_token.is_none(),
            "the member knows the key"
        );

        // The main contact sees THAT the member has dietary information, not WHAT it is.
        let list = person::list(&db, team.clone(), &seed.project, &team_id)
            .await
            .unwrap();
        assert_eq!(list.len(), 2);
        assert!(list[0].person.is_primary, "the main contact comes first");
        let seen = list
            .iter()
            .find(|v| v.person.id == member.person.id)
            .unwrap();
        assert!(seen.has_diets && seen.consented);
        assert!(seen.person.diets.is_none() && seen.person.diets_consent_version.is_none());
        assert!(seen.person.access_token.is_some(), "to pass the link on");
        // and the main contact may keep the contact data in order
        let renamed = person::update(
            &db,
            team.clone(),
            &seed.project,
            &team_id,
            &member.person.id,
            PersonChange {
                phone: Some("0170".into()),
                ..change("Anna B.", None, None)
            },
        )
        .await
        .unwrap();
        assert_eq!(renamed.person.phone.as_deref(), Some("0170"));
        // without touching the member's dietary information
        let owner_view = person::get(
            &db,
            Actor::Owner(OWNER.to_string()),
            &seed.project,
            &team_id,
            &member.person.id,
        )
        .await
        .unwrap();
        assert_eq!(owner_view.person.diets.as_deref(), Some("nuts"));

        // Deleting the dietary information is the withdrawal: nothing stays, not even the record.
        let withdrawn = person::update(
            &db,
            own.clone(),
            &seed.project,
            &team_id,
            &member.person.id,
            change("Anna B.", None, None),
        )
        .await
        .unwrap();
        assert!(withdrawn.person.diets.is_none() && withdrawn.person.diets_consent_at.is_none());
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "needs DATABASE_URL"]
    async fn a_key_only_opens_what_it_belongs_to(pool: PgPool) {
        let seed = seed_project(&pool, OWNER).await;
        let other = seed_project(&pool, "other-organiser").await;
        let db = Database { pool: pool.clone() };
        let team = Actor::Team(KEY.to_string());

        let member = person::create_member(
            &db,
            team.clone(),
            &seed.project,
            &seed.teams[0],
            new_member("Anna", None, None),
        )
        .await
        .unwrap();
        let key = member.person.access_token.clone().unwrap();
        let id = member.person.id;

        // the right key, but a team of another project / another team: nothing
        let own = Actor::Person(key.clone());
        assert!(
            person::get(&db, own.clone(), &other.project, &seed.teams[0], &id)
                .await
                .is_err()
        );
        assert!(
            person::get(&db, own.clone(), &seed.project, &seed.teams[1], &id)
                .await
                .is_err()
        );
        // another person id (e.g. the main contact), a wrong key: the same answer
        let main_id = person::list(&db, team.clone(), &seed.project, &seed.teams[0])
            .await
            .unwrap()[0]
            .person
            .id;
        assert!(matches!(
            person::get(&db, own.clone(), &seed.project, &seed.teams[0], &main_id).await,
            Err(AppError::PersonNotFound)
        ));
        assert!(matches!(
            person::get(
                &db,
                Actor::Person("wrong".into()),
                &seed.project,
                &seed.teams[0],
                &id
            )
            .await,
            Err(AppError::PersonNotFound)
        ));
        // a member can neither list the team nor add members
        assert!(
            person::list(&db, own.clone(), &seed.project, &seed.teams[0])
                .await
                .is_err()
        );
        assert!(
            person::create_member(
                &db,
                own.clone(),
                &seed.project,
                &seed.teams[0],
                new_member("X", None, None)
            )
            .await
            .is_err()
        );
        // the key of the other team does not open this team's persons (id mismatch -> not found)
        assert!(
            person::get(&db, team.clone(), &seed.project, &seed.teams[1], &id)
                .await
                .is_err()
        );
        // an organiser of another project has no access at all
        let stranger = Actor::Owner("other-organiser".to_string());
        assert!(
            person::list(&db, stranger.clone(), &seed.project, &seed.teams[0])
                .await
                .is_err()
        );
        assert!(
            person::get(&db, stranger, &seed.project, &seed.teams[0], &id)
                .await
                .is_err()
        );
        // the member sees the own record fully, the key is not echoed
        let seen = person::get(&db, own, &seed.project, &seed.teams[0], &id)
            .await
            .unwrap();
        assert_eq!(seen.person.name, "Anna");
        assert!(seen.person.access_token.is_none());
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "needs DATABASE_URL"]
    async fn after_the_deadline_only_withdrawals_remain_and_deleting_is_always_possible(
        pool: PgPool,
    ) {
        let seed = seed_project(&pool, OWNER).await;
        let db = Database { pool: pool.clone() };
        let team = Actor::Team(KEY.to_string());
        let team_id = seed.teams[0];

        let member = person::create_member(
            &db,
            team.clone(),
            &seed.project,
            &team_id,
            new_member("Anna", None, None),
        )
        .await
        .unwrap();
        let own = Actor::Person(member.person.access_token.clone().unwrap());
        person::update(
            &db,
            own.clone(),
            &seed.project,
            &team_id,
            &member.person.id,
            change("Anna", Some("vegan"), Some("v1")),
        )
        .await
        .unwrap();

        sqlx::query("UPDATE share SET edit_deadline = now() - interval '1 day' WHERE id = $1")
            .bind(seed.project)
            .execute(&pool)
            .await
            .unwrap();

        // changes and new members are locked ...
        assert!(
            person::update(
                &db,
                own.clone(),
                &seed.project,
                &team_id,
                &member.person.id,
                change("Anna B.", Some("vegan"), None)
            )
            .await
            .is_err()
        );
        assert!(
            person::create_member(
                &db,
                team.clone(),
                &seed.project,
                &team_id,
                new_member("Ben", None, None)
            )
            .await
            .is_err()
        );
        // ... the withdrawal and the deletion are not
        person::update(
            &db,
            own.clone(),
            &seed.project,
            &team_id,
            &member.person.id,
            change("Anna", None, None),
        )
        .await
        .expect("withdraw after the deadline");
        person::delete(&db, own.clone(), &seed.project, &team_id, &member.person.id)
            .await
            .expect("delete after the deadline");
        assert_eq!(
            count_where(
                &pool,
                &format!(
                    "SELECT COUNT(*) FROM person WHERE id = '{}'",
                    member.person.id
                )
            )
            .await,
            0
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "needs DATABASE_URL"]
    async fn the_main_contact_belongs_to_the_team_and_the_team_size_is_limited(pool: PgPool) {
        let seed = seed_project(&pool, OWNER).await;
        let db = Database { pool: pool.clone() };
        let team = Actor::Team(KEY.to_string());
        let team_id = seed.teams[0];

        let main = person::list(&db, team.clone(), &seed.project, &team_id)
            .await
            .unwrap()
            .remove(0);
        assert!(main.person.is_primary);
        // it is changed with the team and deleted with the team, not on its own
        assert!(
            person::update(
                &db,
                team.clone(),
                &seed.project,
                &team_id,
                &main.person.id,
                change("X", None, None)
            )
            .await
            .is_err()
        );
        assert!(
            person::delete(&db, team.clone(), &seed.project, &team_id, &main.person.id)
                .await
                .is_err()
        );

        // at most 20 persons including the main contact
        for i in 0..19 {
            person::create_member(
                &db,
                team.clone(),
                &seed.project,
                &team_id,
                new_member(&format!("M{i}"), None, None),
            )
            .await
            .unwrap();
        }
        assert!(
            person::create_member(
                &db,
                team.clone(),
                &seed.project,
                &team_id,
                new_member("one too many", None, None)
            )
            .await
            .is_err()
        );

        // a member of the team is deleted with the team's cancellation
        let mut mutable = Database { pool: pool.clone() };
        team::cancel_by_token(&mut mutable, KEY, &seed.project, &team_id)
            .await
            .unwrap();
        assert_eq!(
            count_where(
                &pool,
                &format!("SELECT COUNT(*) FROM person WHERE team_id = '{team_id}'")
            )
            .await,
            0
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "needs DATABASE_URL"]
    async fn a_new_address_for_a_member_sends_the_link_there_and_the_organiser_may_edit_everything(
        pool: PgPool,
    ) {
        let seed = seed_project(&pool, OWNER).await;
        let db = Database { pool: pool.clone() };
        let team_id = seed.teams[0];
        let owner = Actor::Owner(OWNER.to_string());

        // no address, no mail
        let member = person::create_member(
            &db,
            owner.clone(),
            &seed.project,
            &team_id,
            new_member("Anna", None, None),
        )
        .await
        .unwrap();
        assert_eq!(
            count_where(
                &pool,
                "SELECT COUNT(*) FROM email_outbox WHERE email_type = 'person_invitation'"
            )
            .await,
            0
        );
        // an address is set later: now the member gets the link
        person::update(
            &db,
            owner.clone(),
            &seed.project,
            &team_id,
            &member.person.id,
            PersonChange {
                mail: Some("anna@example.org".into()),
                ..change("Anna", Some("nuts"), None)
            },
        )
        .await
        .unwrap();
        assert_eq!(
            count_where(
                &pool,
                "SELECT COUNT(*) FROM email_outbox WHERE email_type = 'person_invitation'"
            )
            .await,
            1
        );
        // the organiser enters diets without a consent record; they are not passed on in the plan
        let stored = person::get(&db, owner, &seed.project, &team_id, &member.person.id)
            .await
            .unwrap();
        assert_eq!(stored.person.diets.as_deref(), Some("nuts"));
        assert!(stored.person.diets_consent_at.is_none() && !stored.consented);
    }
}
