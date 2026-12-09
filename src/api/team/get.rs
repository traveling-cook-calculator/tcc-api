use axum::{
    Extension,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Json, Response},
};
use axum_extra::TypedHeader;
use chrono::{DateTime, Utc};
use headers::{Authorization, authorization::Bearer};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::Validate;

use crate::{
    AppState,
    api::{
        PaginationInfo,
        auth::{ACCESS_TOKEN_HEADER, Claims},
        common::AddressDTO,
    },
    application::team,
    domain::team::{MAX_GUEST_VERIFICATION_RESENDS, Team, TeamSortOption, TeamStatus},
    error::AppError,
};

use super::get_user_id;

#[derive(Debug, Deserialize, Validate)]
pub struct ListTeamQuery {
    #[validate(range(min = 1, message = "must be at least 1"))]
    pub page: Option<u8>,
    #[validate(range(min = 1, max = 128, message = "must be between 1 and 128"))]
    pub limit: Option<u8>,
    #[allow(dead_code)]
    pub sort: Option<TeamSortOptionDTO>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamSortOptionDTO {
    NameAsc,
    NameDesc,
    CreatedAsc,
    CreatedDesc,
}

impl TeamSortOptionDTO {
    fn to_domain(self) -> TeamSortOption {
        match self {
            TeamSortOptionDTO::CreatedAsc => TeamSortOption::CreatedAsc,
            TeamSortOptionDTO::CreatedDesc => TeamSortOption::CreatedDesc,
            TeamSortOptionDTO::NameAsc => TeamSortOption::NameAsc,
            TeamSortOptionDTO::NameDesc => TeamSortOption::NameDesc,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TeamListResponse {
    pub data: Vec<TeamMetaDTO>,
    pub pagination: PaginationInfo,
}

impl IntoResponse for TeamListResponse {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

/// Team status (REST representation)
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamStatusDTO {
    Active,
    Review,
    Canceled,
}

impl TeamStatusDTO {
    pub(super) fn from_domain(status: TeamStatus) -> Self {
        match status {
            TeamStatus::Active => TeamStatusDTO::Active,
            TeamStatus::Review => TeamStatusDTO::Review,
            TeamStatus::Canceled => TeamStatusDTO::Canceled,
        }
    }

    pub(crate) fn to_domain(&self) -> TeamStatus {
        match self {
            TeamStatusDTO::Active => TeamStatus::Active,
            TeamStatusDTO::Review => TeamStatus::Review,
            TeamStatusDTO::Canceled => TeamStatus::Canceled,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamDTO {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub address: AddressDTO,
    pub mail: Option<String>,
    pub phone: Option<String>,
    pub members: Option<u32>,
    pub diets: Option<String>,
    /// Name of the main contact person (the team name if none was given).
    pub contact_name: Option<String>,
    pub created_by_user: Option<String>,
    pub created: DateTime<Utc>,
    pub edited: DateTime<Utc>,
    pub status: TeamStatusDTO,
    pub canceled_at: Option<DateTime<Utc>>,
    pub cancel_reason: Option<String>,
    pub email_verified_at: Option<DateTime<Utc>>,
    pub last_route_hash: Option<String>,
    pub access_token: String,
}

impl TeamDTO {
    pub fn from_domain(team: Team) -> Self {
        TeamDTO {
            id: team.id,
            project_id: team.project_id,
            name: team.name,
            address: AddressDTO::from_domain(team.address),
            mail: team.mail,
            phone: team.phone,
            members: team.members,
            diets: team.diets,
            contact_name: team.contact_name,
            created_by_user: team.created_by_user,
            created: team.created,
            edited: team.edited,
            status: TeamStatusDTO::from_domain(team.status),
            canceled_at: team.canceled_at,
            cancel_reason: team.cancel_reason,
            email_verified_at: team.email_verified_at,
            last_route_hash: team.last_route_hash,
            access_token: team.access_token,
        }
    }
}

impl IntoResponse for TeamDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

/// What the team itself (access token) gets to see of its record. Deliberately slimmer than
/// `TeamDTO`: no organiser id (`created_by_user`), no internal route hash, and not its own
/// token again.
#[derive(Debug, Clone, Serialize)]
pub struct TeamSelfDTO {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub address: AddressDTO,
    pub mail: Option<String>,
    pub phone: Option<String>,
    pub members: Option<u32>,
    pub diets: Option<String>,
    /// Name of the main contact person (the team name if none was given).
    pub contact_name: Option<String>,
    pub created: DateTime<Utc>,
    pub edited: DateTime<Utc>,
    pub status: TeamStatusDTO,
    pub canceled_at: Option<DateTime<Utc>>,
    pub cancel_reason: Option<String>,
    /// `None` while the mail address is not confirmed (or there is no address).
    pub email_verified_at: Option<DateTime<Utc>>,
    /// How often the team may still ask for the invitation mail again (the page disables its
    /// button at 0 instead of sending a request that would be refused).
    pub verification_resends_left: u8,
}

impl TeamSelfDTO {
    pub fn from_domain(team: Team) -> Self {
        TeamSelfDTO {
            id: team.id,
            project_id: team.project_id,
            name: team.name,
            address: AddressDTO::from_domain(team.address),
            mail: team.mail,
            phone: team.phone,
            members: team.members,
            diets: team.diets,
            contact_name: team.contact_name,
            created: team.created,
            edited: team.edited,
            status: TeamStatusDTO::from_domain(team.status),
            canceled_at: team.canceled_at,
            cancel_reason: team.cancel_reason,
            email_verified_at: team.email_verified_at,
            verification_resends_left: u8::try_from(
                MAX_GUEST_VERIFICATION_RESENDS.saturating_sub(team.verification_resend_count),
            )
            .unwrap_or(0),
        }
    }
}

/// The organiser gets the full record, the team its own slim view.
pub enum TeamResponse {
    Admin(TeamDTO),
    Participant(TeamSelfDTO),
}

impl IntoResponse for TeamResponse {
    fn into_response(self) -> Response {
        match self {
            TeamResponse::Admin(team) => team.into_response(),
            TeamResponse::Participant(team) => (StatusCode::OK, Json(team)).into_response(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamMetaDTO {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub mail: bool,
    pub phone: bool,
    pub members: Option<u32>,
    pub diets: bool,
    pub created_by_user: Option<String>,
    pub created: DateTime<Utc>,
    pub edited: DateTime<Utc>,
    pub status: TeamStatusDTO,
    pub canceled_at: Option<DateTime<Utc>>,
    pub email_verified: bool,
}

impl TeamMetaDTO {
    pub fn from_domain(team: &Team) -> Self {
        TeamMetaDTO {
            id: team.id,
            project_id: team.project_id,
            name: team.name.clone(),
            mail: team.mail.is_some(),
            phone: team.phone.is_some(),
            members: team.members,
            diets: team.diets.is_some(),
            created_by_user: team.created_by_user.clone(),
            created: team.created,
            edited: team.edited,
            status: TeamStatusDTO::from_domain(team.status),
            canceled_at: team.canceled_at,
            email_verified: team.email_verified_at.is_some(),
        }
    }
}

impl IntoResponse for TeamMetaDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

const DEFAULT_LIMIT: u8 = 20;
const MAX_LIMIT: u8 = 100;

/// List all teams for a Project project.
#[tracing::instrument(skip(claims, state))]
pub(super) async fn list_teams(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
    Path(project_id): Path<Uuid>,
    Query(params): Query<ListTeamQuery>,
) -> Result<TeamListResponse, AppError> {
    params.validate()?;

    let page = params.page.unwrap_or(1).max(1);
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let offset = (page - 1) * limit;
    let team_sort_option = params.sort.map(TeamSortOptionDTO::to_domain);

    let (total, data) = team::get_list(
        &state.db,
        &project_id,
        &claims.sub,
        limit,
        offset,
        team_sort_option,
    )
    .await?;

    let data = data.iter().map(TeamMetaDTO::from_domain).collect();

    let total_pages = total.div_ceil(limit);

    Ok(TeamListResponse {
        data,
        pagination: PaginationInfo {
            page,
            limit,
            total,
            total_pages,
            has_next: page < total_pages,
            has_prev: page > 1,
        },
    })
}

/// Team details. URL structure identical to all other team routes.
/// - Admin: `Authorization: Bearer <JWT>` — edit_deadline is deliberately
///   not included (the admin sets it directly via the share config; a
///   dedicated lookup here would be unnecessary work).
/// - Participant: `X-Access-Token: <token>`, must match project_id/
///   team_id in the path.
#[tracing::instrument(skip(auth, state, headers))]
pub(super) async fn get_team(
    State(state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<TeamResponse, AppError> {
    if let Some(user_id) = get_user_id(&auth, &state.auth).await? {
        let team = team::get(&state.db, &project_id, &user_id, &team_id).await?;
        Ok(TeamResponse::Admin(TeamDTO::from_domain(team)))
    } else {
        let access_token = headers
            .get(ACCESS_TOKEN_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| AppError::missing_header(ACCESS_TOKEN_HEADER.to_string()))?;

        let team = team::get_by_token(&state.db, &project_id, &team_id, access_token).await?;

        Ok(TeamResponse::Participant(TeamSelfDTO::from_domain(team)))
    }
}
