//! Data subject rights of the logged-in organiser:
//!
//! * `GET /me/export`  – everything stored about the user (Art. 15, 20 GDPR),
//! * `DELETE /me?confirm=true` – delete all projects of the user (Art. 17).
//!
//! Both only ever touch the data of the user in the token.

use axum::{
    Extension, Json, Router,
    extract::{Query, State},
    http::{HeaderValue, header},
    middleware::from_fn_with_state,
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    AppState,
    api::auth::{Claims, USER_ROLE, require_permission},
    application::account::{self, ProjectExport, TeamExport},
    error::AppError,
    telemetry::metrics::metrics,
};

pub fn routes(app_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/me/export", get(export_account))
        .route("/me", axum::routing::delete(erase_account))
        .route("/me/terms", get(get_terms).put(accept_terms))
        .route_layer(from_fn_with_state(
            app_state.clone(),
            require_permission(USER_ROLE),
        ))
}

fn privacy_request(kind: &'static str) {
    metrics()
        .privacy_requests
        .add(1, &[opentelemetry::KeyValue::new("type", kind)]);
}

#[derive(Serialize)]
struct AddressOut {
    address: String,
    latitude: f64,
    longitude: f64,
}

#[derive(Serialize)]
struct PointOut {
    name: String,
    time: String,
    address: AddressOut,
}

#[derive(Serialize)]
struct TeamOut {
    id: Uuid,
    name: String,
    address: AddressOut,
    mail: Option<String>,
    phone: Option<String>,
    members: Option<u32>,
    diets: Option<String>,
    status: String,
    created: DateTime<Utc>,
    edited: DateTime<Utc>,
    canceled_at: Option<DateTime<Utc>>,
    cancel_reason: Option<String>,
    email_verified_at: Option<DateTime<Utc>>,
    persons: Vec<PersonOut>,
    notes: Vec<NoteOut>,
    audit_log: Vec<AuditOut>,
}

#[derive(Serialize)]
struct PersonOut {
    id: Uuid,
    is_primary: bool,
    name: String,
    mail: Option<String>,
    phone: Option<String>,
    diets: Option<String>,
    diets_consent_at: Option<DateTime<Utc>>,
    diets_consent_version: Option<String>,
    created: DateTime<Utc>,
    edited: DateTime<Utc>,
}

#[derive(Serialize)]
struct NoteOut {
    id: Uuid,
    headline: String,
    content: String,
    created: DateTime<Utc>,
}

#[derive(Serialize)]
struct AuditOut {
    actor_type: String,
    action: String,
    changes: Value,
    created_at: DateTime<Utc>,
}

fn address_out(a: &crate::domain::address::Address) -> AddressOut {
    AddressOut {
        address: a.address.clone(),
        latitude: a.latitude,
        longitude: a.longitude,
    }
}

fn point_out(p: &crate::domain::project::Point) -> PointOut {
    PointOut {
        name: p.name.clone(),
        time: p.time.clone(),
        address: address_out(&p.address),
    }
}

// The secret access token of a team is deliberately NOT part of the export:
// it is a credential, not data about the person.
fn team_out(t: &TeamExport) -> TeamOut {
    TeamOut {
        id: t.team.id,
        name: t.team.name.clone(),
        address: address_out(&t.team.address),
        mail: t.team.mail.clone(),
        phone: t.team.phone.clone(),
        members: t.team.members,
        diets: t.team.diets.clone(),
        status: format!("{:?}", t.team.status).to_lowercase(),
        created: t.team.created,
        edited: t.team.edited,
        canceled_at: t.team.canceled_at,
        cancel_reason: t.team.cancel_reason.clone(),
        email_verified_at: t.team.email_verified_at,
        persons: t
            .persons
            .iter()
            .map(|p| PersonOut {
                id: p.id,
                is_primary: p.is_primary,
                name: p.name.clone(),
                mail: p.mail.clone(),
                phone: p.phone.clone(),
                diets: p.diets.clone(),
                diets_consent_at: p.diets_consent_at,
                diets_consent_version: p.diets_consent_version.clone(),
                created: p.created,
                edited: p.edited,
            })
            .collect(),
        notes: t
            .notes
            .iter()
            .map(|n| NoteOut {
                id: n.id,
                headline: n.headline.clone(),
                content: n.content.clone(),
                created: n.created,
            })
            .collect(),
        audit_log: t
            .audit_log
            .iter()
            .map(|a| AuditOut {
                actor_type: format!("{:?}", a.actor_type).to_lowercase(),
                action: format!("{:?}", a.action),
                changes: a.changes.clone(),
                created_at: a.created_at,
            })
            .collect(),
    }
}

fn project_out(p: &ProjectExport) -> Value {
    json!({
        "id": p.project.id,
        "name": p.project.name,
        "created": p.project.created,
        "edited": p.project.edited,
        "occur": p.project.occur,
        "admin_notification_email": p.project.admin_notification_email,
        "end_point": p.end_point.as_ref().map(point_out),
        "courses": p.courses.iter().map(|c| json!({"id": c.id, "name": c.name, "time": c.time})).collect::<Vec<_>>(),
        "registration": p.share.as_ref().map(|s| json!({
            "invite_text": s.invite_text,
            "require_email_verification": s.require_email_verification,
            "default_needs_check": s.default_needs_check,
            "max_teams": s.max_teams,
            "registration_deadline": s.registration_deadline,
            "edit_deadline": s.edit_deadline,
            "created": s.created,
        })),
        "plan": p.plan.as_ref().map(|pl| json!({
            "stale_at": pl.stale_at,
            "hostings": pl.hosting_list.iter().map(|h| json!({
                "course": h.name, "host": h.host, "guests": h.guest_list
            })).collect::<Vec<_>>(),
        })),
        "teams": p.teams.iter().map(team_out).collect::<Vec<_>>(),
    })
}

/// Everything stored about the user, as a JSON file for download.
#[tracing::instrument(skip_all)]
async fn export_account(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
) -> Result<Response, AppError> {
    let projects = account::export(&state.db, &claims.sub).await?;
    privacy_request("export");
    tracing::info!(
        event.name = "privacy.export",
        projects = projects.len(),
        "Account data exported"
    );

    let terms = account::terms_history(&state.db, &claims.sub).await?;
    let body = json!({
        "exported_at": Utc::now(),
        "user_id": claims.sub,
        "terms_accepted": terms.iter().map(|(version, at)| json!({
            "version": version, "accepted_at": at
        })).collect::<Vec<_>>(),
        "projects": projects.iter().map(project_out).collect::<Vec<_>>(),
        "note": "Uploaded images of the schedule designs are available through the design image endpoints. Access tokens of teams are credentials and not part of the export.",
    });
    let mut response = Json(body).into_response();
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"tcc-export.json\""),
    );
    Ok(response)
}

#[derive(Serialize)]
struct TermsStatus {
    /// The version an organiser has to accept to create projects.
    current_version: &'static str,
    /// The user has accepted `current_version`.
    accepted: bool,
}

/// Whether the user has accepted the current terms of use.
#[tracing::instrument(skip_all)]
async fn get_terms(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
) -> Result<Json<TermsStatus>, AppError> {
    Ok(Json(TermsStatus {
        current_version: account::TERMS_VERSION,
        accepted: account::terms_accepted(&state.db, &claims.sub).await?,
    }))
}

#[derive(Debug, Deserialize)]
struct AcceptTermsRequest {
    version: String,
}

/// The user accepts the terms of use (which contain the data processing agreement). Only the
/// current version can be accepted; the time is stored as proof.
#[tracing::instrument(skip_all)]
async fn accept_terms(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
    Json(payload): Json<AcceptTermsRequest>,
) -> Result<Json<TermsStatus>, AppError> {
    account::accept_terms(&state.db, &claims.sub, &payload.version).await?;
    Ok(Json(TermsStatus {
        current_version: account::TERMS_VERSION,
        accepted: true,
    }))
}

#[derive(Debug, Deserialize)]
struct EraseQuery {
    /// Must be `true`: protects against an accidental call.
    confirm: Option<bool>,
}

#[derive(Serialize)]
struct EraseResult {
    deleted_projects: u64,
}

/// Deletes all projects of the user. Repeating the call is safe. The identity
/// at the auth server is not touched, that is the job of the frontend /
/// the auth server administration.
#[tracing::instrument(skip_all)]
async fn erase_account(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Query(query): Query<EraseQuery>,
) -> Result<Json<EraseResult>, AppError> {
    if query.confirm != Some(true) {
        return Err(AppError::bad_request(
            "Add ?confirm=true to delete all data of your account",
        ));
    }
    let deleted = account::erase(&mut state.db, &claims.sub).await?;
    privacy_request("erase_account");
    tracing::info!(
        event.name = "privacy.account_erased",
        projects = deleted,
        "Account data erased"
    );
    Ok(Json(EraseResult {
        deleted_projects: deleted,
    }))
}
