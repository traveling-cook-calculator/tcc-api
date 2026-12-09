use axum::{
    Extension,
    extract::{Path, State},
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
        auth::{ACCESS_TOKEN_HEADER, Claims},
        common::AddressDTO,
        course::CourseDTO,
        team::get_user_id,
    },
    application::plan,
    domain::{Course, person::Person, plan::Plan, team::Team},
    error::AppError,
    infrastructure::db::person::PersonRepository,
};

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
pub struct HostingDTO {
    pub name: Uuid,
    pub host: Uuid,
    #[validate(length(min = 1, max = 5, message = "must be between 1 and 5 characters"))]
    pub guest_list: Vec<Uuid>,
}

impl HostingDTO {
    pub fn from_domain(hosting: plan::Hosting) -> Self {
        HostingDTO {
            name: hosting.name,
            host: hosting.host,
            guest_list: hosting.guest_list,
        }
    }

    pub fn to_domain(&self) -> plan::Hosting {
        plan::Hosting {
            name: self.name,
            host: self.host,
            guest_list: self.guest_list.clone(),
        }
    }
}

impl IntoResponse for HostingDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
pub struct PlanDTO {
    #[validate(length(min = 1, max = 200, message = "must be between 1 and 200 Hostings"))]
    pub hosting_list: Vec<HostingDTO>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_since: Option<DateTime<Utc>>,
}

impl PlanDTO {
    pub fn from_domain(plan: Plan) -> Self {
        PlanDTO {
            hosting_list: plan
                .hosting_list
                .into_iter()
                .map(HostingDTO::from_domain)
                .collect(),
            stale_since: plan.stale_at,
        }
    }
}

impl IntoResponse for PlanDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

/// A way to reach a team: the name of the person and its number. A team shows up to two, so
/// that somebody picks up when the main contact is busy cooking.
#[derive(Debug, Clone, Serialize)]
pub struct ContactDTO {
    pub name: String,
    pub phone: String,
}

/// Dietary information of one person, shown to the hosts. Only what the person consented to be
/// passed on (the consent is recorded with the entry).
#[derive(Debug, Clone, Serialize)]
pub struct DietNoteDTO {
    pub person: String,
    pub text: String,
}

const MAX_CONTACTS: usize = 2;

/// The numbers of a team: the main contact first, then the members in the order they joined.
fn contacts_of(team_id: &Uuid, persons: &[Person]) -> Vec<ContactDTO> {
    persons
        .iter()
        .filter(|person| person.team_id == *team_id)
        .filter_map(|person| {
            let phone = person
                .phone
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())?;
            Some(ContactDTO {
                name: person.name.clone(),
                phone: phone.to_string(),
            })
        })
        .take(MAX_CONTACTS)
        .collect()
}

/// The dietary notes of a team's persons that were consented to be passed on.
fn diet_notes_of(team_id: &Uuid, persons: &[Person]) -> Vec<DietNoteDTO> {
    persons
        .iter()
        .filter(|person| person.team_id == *team_id && person.diets_consent_at.is_some())
        .filter_map(|person| {
            let text = person
                .diets
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())?;
            Some(DietNoteDTO {
                person: person.name.clone(),
                text: text.to_string(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamHostDTO {
    pub name: String,
    pub address: AddressDTO,
    pub contacts: Vec<ContactDTO>,
    pub members: Option<u32>,
    pub diet_notes: Vec<DietNoteDTO>,
}
impl TeamHostDTO {
    fn from_domain(host: Team, persons: &[Person]) -> TeamHostDTO {
        TeamHostDTO {
            contacts: contacts_of(&host.id, persons),
            diet_notes: diet_notes_of(&host.id, persons),
            name: host.name,
            address: AddressDTO::from_domain(host.address),
            members: host.members,
        }
    }
}

impl IntoResponse for TeamHostDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HostDTO {
    pub name: String,
    pub address: AddressDTO,
    pub contacts: Vec<ContactDTO>,
}
impl HostDTO {
    fn from_domain(team: Team, persons: &[Person]) -> Self {
        HostDTO {
            contacts: contacts_of(&team.id, persons),
            name: team.name,
            address: AddressDTO::from_domain(team.address),
        }
    }
}

impl IntoResponse for HostDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GuestDTO {
    pub name: String,
    pub contacts: Vec<ContactDTO>,
    pub members: Option<u32>,
    pub diet_notes: Vec<DietNoteDTO>,
}
impl GuestDTO {
    fn from_domain(team: Team, persons: &[Person]) -> Self {
        GuestDTO {
            contacts: contacts_of(&team.id, persons),
            diet_notes: diet_notes_of(&team.id, persons),
            name: team.name,
            members: team.members,
        }
    }
}

impl IntoResponse for GuestDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamPlanDTO {
    host: TeamHostDTO,
    host_guest: Vec<GuestDTO>,
    visitations: Vec<(CourseDTO, HostDTO)>,
}

impl TeamPlanDTO {
    fn from_domain(
        team_id: &Uuid,
        team_list: Vec<Team>,
        course_list: Vec<Course>,
        guest_id_list: Vec<Uuid>,
        visitations: Vec<(Uuid /*course id*/, Uuid /*team host id*/)>,
        persons: &[Person],
    ) -> Result<TeamPlanDTO, AppError> {
        let host = team_list
            .iter()
            .find(|team| team.id == *team_id)
            .ok_or_else(|| {
                AppError::internal_error(anyhow::Error::msg(format!("Team {} not found", team_id)))
            })?;

        let guest_list = team_list
            .iter()
            .filter(|t| guest_id_list.contains(&t.id))
            .map(|g| GuestDTO::from_domain(g.clone(), persons))
            .collect();

        let mut visitations_list = Vec::new();

        for (course_id, host_team_id) in &visitations {
            let course = course_list
                .iter()
                .find(|c| c.id == *course_id)
                .ok_or_else(|| {
                    AppError::internal_error(anyhow::Error::msg(format!(
                        "Course {} not found",
                        course_id
                    )))
                })?;

            let host_team = team_list
                .iter()
                .find(|t| t.id == *host_team_id)
                .ok_or_else(|| {
                    AppError::internal_error(anyhow::Error::msg(format!(
                        "Team {} not found",
                        host_team_id
                    )))
                })?;

            visitations_list.push((
                CourseDTO::from_domain(course.clone()),
                HostDTO::from_domain(host_team.clone(), persons),
            ));
        }

        let team_plan = TeamPlanDTO {
            host: TeamHostDTO::from_domain(host.clone(), persons),
            host_guest: guest_list,
            visitations: visitations_list,
        };

        Ok(team_plan)
    }
}

impl IntoResponse for TeamPlanDTO {
    fn into_response(self) -> Response {
        (StatusCode::OK, Json(self)).into_response()
    }
}

/// Get complete event plan
#[tracing::instrument(skip(claims, state))]
pub(super) async fn get_plan(
    Extension(claims): Extension<Claims>,
    State(state): State<AppState>,
    Path(project_id): Path<Uuid>,
) -> Result<PlanDTO, AppError> {
    let result = plan::get_by_id(&state.db, &project_id, &claims.sub).await?;
    Ok(PlanDTO::from_domain(result))
}

/// Get complete event plan
#[tracing::instrument(skip(state, auth, headers))]
pub(super) async fn get_team_plan(
    State(state): State<AppState>,
    Path((project_id, team_id)): Path<(Uuid, Uuid)>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
    headers: HeaderMap,
) -> Result<TeamPlanDTO, AppError> {
    let user_id = get_user_id(&auth, &state.auth).await?;
    let access_token = headers
        .get(ACCESS_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok());

    let (team_list, course_list, guest_id_list, visitations) = plan::get_team_plan_by_id(
        &state.db,
        &project_id,
        &team_id,
        user_id.as_deref(),
        access_token,
    )
    .await?;

    // The persons of every team that appears in this plan: the contact numbers and the dietary
    // notes (those that were consented to) come from them.
    let team_ids: Vec<Uuid> = team_list.iter().map(|team| team.id).collect();
    let persons = PersonRepository
        .select_for_teams(&state.db.pool, &team_ids)
        .await?;

    let team_plan = TeamPlanDTO::from_domain(
        &team_id,
        team_list,
        course_list,
        guest_id_list,
        visitations,
        &persons,
    )?;

    Ok(team_plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(
        team: Uuid,
        name: &str,
        phone: Option<&str>,
        diets: Option<&str>,
        consent: bool,
    ) -> Person {
        Person {
            id: Uuid::new_v4(),
            team_id: team,
            is_primary: false,
            name: name.into(),
            mail: None,
            phone: phone.map(str::to_string),
            diets: diets.map(str::to_string),
            diets_consent_at: consent.then(Utc::now),
            diets_consent_version: consent.then(|| "v1".to_string()),
            access_token: None,
            created: Utc::now(),
            edited: Utc::now(),
        }
    }

    #[test]
    fn a_team_shows_at_most_two_numbers_and_only_of_its_own_persons() {
        let team = Uuid::new_v4();
        let other = Uuid::new_v4();
        let persons = vec![
            person(team, "Main", Some("0151"), None, false),
            person(other, "Stranger", Some("0999"), None, false),
            person(team, "No number", None, None, false),
            person(team, "Second", Some(" 0170 "), None, false),
            person(team, "Third", Some("0171"), None, false),
        ];
        let contacts = contacts_of(&team, &persons);
        assert_eq!(contacts.len(), 2);
        assert_eq!(
            (contacts[0].name.as_str(), contacts[0].phone.as_str()),
            ("Main", "0151")
        );
        assert_eq!(
            (contacts[1].name.as_str(), contacts[1].phone.as_str()),
            ("Second", "0170")
        );
    }

    #[test]
    fn only_consented_dietary_information_is_passed_on() {
        let team = Uuid::new_v4();
        let persons = vec![
            person(team, "Anna", None, Some("nuts"), true),
            // typed in by the organiser: no consent record, so not shown to the hosts
            person(team, "Ben", None, Some("vegan"), false),
            person(team, "Cleo", None, Some("  "), true),
            person(Uuid::new_v4(), "Other team", None, Some("dairy"), true),
        ];
        let notes = diet_notes_of(&team, &persons);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            (notes[0].person.as_str(), notes[0].text.as_str()),
            ("Anna", "nuts")
        );
    }
}
