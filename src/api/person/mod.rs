//! The persons of a team: add a member, list, see, change and delete.
//!
//! Three ways to authenticate, never mixed:
//! * `Authorization: Bearer <JWT>`: the organiser (owner of the project),
//! * `X-Access-Token`: the team key, the main contact,
//! * `X-Person-Token`: the own key of a member, valid for that person only.
//!
//! What each of them sees and may change is decided in `application/person.rs`.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_extra::TypedHeader;
use chrono::{DateTime, Utc};
use headers::{Authorization, authorization::Bearer};
use serde::{Deserialize, Serialize};
use tower_governor::GovernorLayer;
use uuid::Uuid;
use validator::Validate;

use crate::{
    AppState,
    api::{
        auth::{ACCESS_TOKEN_HEADER, AuthState, PERSON_TOKEN_HEADER},
        team::get_user_id,
        validated_json::ValidatedJson,
    },
    application::person::{self, Actor, NewPerson, PersonChange, PersonView},
    error::AppError,
};

pub fn routes(app_state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/project/{project_id}/team/{team_id}/person",
            post(create_person)
                .layer(
                    GovernorLayer::new(app_state.strict_limit.clone())
                        .error_handler(crate::rate_limit_response),
                )
                .get(list_persons),
        )
        .route(
            "/project/{project_id}/team/{team_id}/person/{person_id}",
            get(get_person).patch(update_person).delete(delete_person),
        )
        .route(
            "/project/{project_id}/team/{team_id}/person/{person_id}/primary",
            post(make_primary),
        )
}

/// Who asks: the organiser's JWT, else a person's own key, else the team key.
async fn actor(
    auth_state: &AuthState,
    auth: &Option<TypedHeader<Authorization<Bearer>>>,
    headers: &HeaderMap,
) -> Result<Actor, AppError> {
    if let Some(user_id) = get_user_id(auth, auth_state).await? {
        return Ok(Actor::Owner(user_id));
    }
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    if let Some(token) = header(PERSON_TOKEN_HEADER) {
        return Ok(Actor::Person(token));
    }
    if let Some(token) = header(ACCESS_TOKEN_HEADER) {
        return Ok(Actor::Team(token));
    }
    Err(AppError::missing_header(ACCESS_TOKEN_HEADER.to_string()))
}

#[derive(Debug, Serialize)]
pub struct PersonDTO {
    pub id: Uuid,
    pub is_primary: bool,
    pub name: String,
    pub mail: Option<String>,
    pub phone: Option<String>,
    /// Only for those who may see it: the organiser, the person itself, and the main contact for
    /// its own record. Never for the main contact looking at a member.
    pub diets: Option<String>,
    /// The person has dietary information (even if this caller does not see it).
    pub has_diets: bool,
    pub diets_consent_at: Option<DateTime<Utc>>,
    /// The person consented to the processing of the dietary information.
    pub consented: bool,
    /// The member's own key: only for the organiser and the main contact, who passes the link on.
    pub access_token: Option<String>,
    pub created: DateTime<Utc>,
    pub edited: DateTime<Utc>,
}

impl From<PersonView> for PersonDTO {
    fn from(view: PersonView) -> Self {
        let person = view.person;
        PersonDTO {
            id: person.id,
            is_primary: person.is_primary,
            name: person.name,
            mail: person.mail,
            phone: person.phone,
            diets: person.diets,
            has_diets: view.has_diets,
            diets_consent_at: person.diets_consent_at,
            consented: view.consented,
            access_token: person.access_token,
            created: person.created,
            edited: person.edited,
        }
    }
}

impl IntoResponse for PersonDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

#[derive(Debug, Deserialize, Validate)]
pub struct CreatePersonRequest {
    #[validate(length(min = 1, max = 200, message = "must be between 1 and 200 characters"))]
    pub name: String,
    #[validate(
        length(max = 254, message = "must be at most 254 characters"),
        email(message = "must be a valid email address")
    )]
    pub mail: Option<String>,
    #[validate(length(max = 50, message = "must be at most 50 characters"))]
    pub phone: Option<String>,
}

#[derive(Debug, Deserialize, Validate)]
pub struct UpdatePersonRequest {
    #[validate(length(min = 1, max = 200, message = "must be between 1 and 200 characters"))]
    pub name: String,
    #[validate(
        length(max = 254, message = "must be at most 254 characters"),
        email(message = "must be a valid email address")
    )]
    pub mail: Option<String>,
    #[validate(length(max = 50, message = "must be at most 50 characters"))]
    pub phone: Option<String>,
    /// Only the person itself (or the organiser) can set it; for the main contact it is ignored
    /// unless it equals what is stored.
    #[validate(length(max = 500, message = "must be at most 500 characters"))]
    pub diets: Option<String>,
    /// Version of the consent text the person agreed to. Needed whenever `diets` is new or
    /// changed and the person sets it itself.
    #[validate(length(max = 40, message = "must be at most 40 characters"))]
    #[serde(default)]
    pub diets_consent_version: Option<String>,
}

/// Adds a member. The response holds the member's key (for the link), unless the mail does it.
#[tracing::instrument(skip(state, auth, headers, payload))]
async fn create_person(
    State(state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
    ValidatedJson(payload): ValidatedJson<CreatePersonRequest>,
) -> Result<PersonDTO, AppError> {
    let actor = actor(&state.auth, &auth, &headers).await?;
    let view = person::create_member(
        &state.db,
        actor,
        &project_id,
        &team_id,
        NewPerson {
            name: payload.name,
            mail: payload.mail,
            phone: payload.phone,
        },
    )
    .await?;
    Ok(view.into())
}

#[tracing::instrument(skip(state, auth, headers))]
async fn list_persons(
    State(state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<Json<Vec<PersonDTO>>, AppError> {
    let actor = actor(&state.auth, &auth, &headers).await?;
    let views = person::list(&state.db, actor, &project_id, &team_id).await?;
    Ok(Json(views.into_iter().map(PersonDTO::from).collect()))
}

#[tracing::instrument(skip(state, auth, headers))]
async fn get_person(
    State(state): State<AppState>,
    Path((project_id, team_id, person_id)): Path<(Uuid, Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<PersonDTO, AppError> {
    let actor = actor(&state.auth, &auth, &headers).await?;
    Ok(
        person::get(&state.db, actor, &project_id, &team_id, &person_id)
            .await?
            .into(),
    )
}

#[tracing::instrument(skip(state, auth, headers, payload))]
async fn update_person(
    State(state): State<AppState>,
    Path((project_id, team_id, person_id)): Path<(Uuid, Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
    ValidatedJson(payload): ValidatedJson<UpdatePersonRequest>,
) -> Result<PersonDTO, AppError> {
    let actor = actor(&state.auth, &auth, &headers).await?;
    let view = person::update(
        &state.db,
        actor,
        &project_id,
        &team_id,
        &person_id,
        PersonChange {
            name: payload.name,
            mail: payload.mail,
            phone: payload.phone,
            diets: payload.diets,
            diets_consent_version: payload.diets_consent_version,
        },
    )
    .await?;
    Ok(view.into())
}

#[tracing::instrument(skip(state, auth, headers))]
async fn delete_person(
    State(state): State<AppState>,
    Path((project_id, team_id, person_id)): Path<(Uuid, Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<(), AppError> {
    let actor = actor(&state.auth, &auth, &headers).await?;
    person::delete(&state.db, actor, &project_id, &team_id, &person_id).await
}

/// Makes the person the main contact of the team (organiser or team key). The team data is the
/// data of the main contact, so it changes with them; the former main contact becomes a member.
#[tracing::instrument(skip(state, auth, headers))]
async fn make_primary(
    State(state): State<AppState>,
    Path((project_id, team_id, person_id)): Path<(Uuid, Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<PersonDTO, AppError> {
    let actor = actor(&state.auth, &auth, &headers).await?;
    Ok(
        person::make_primary(&state.db, actor, &project_id, &team_id, &person_id)
            .await?
            .into(),
    )
}
