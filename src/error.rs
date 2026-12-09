use axum::{
    Json,
    extract::rejection::JsonRejection,
    http::{HeaderValue, header::RETRY_AFTER},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde_json::json;
use thiserror::Error;
use uuid::Uuid;
use validator::ValidationErrors;

use crate::domain::team::RequiredField;

#[derive(Debug, Error)]
pub enum InvalidTeamIdReason {
    #[error(
        "the number of provided team ids does not match the number of teams found in the project"
    )]
    TeamCountMismatch,

    #[error("one or more teams are canceled and cannot receive emails")]
    TeamCanceled,

    #[error("one or more teams do not have an email address")]
    TeamMissingEmail,

    #[error("one or more teams are not in the plan")]
    TeamNotInPlan,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Address with id {0} not found")]
    AddressNotFound(Uuid),

    #[error("Project with id {0} not found")]
    ProjectNotFound(Uuid),

    #[error("Forbidden: {0}")]
    Forbidden(String),

    #[error("Audit log of team {0} is full ({1} entries); the team can no longer be modified")]
    AuditLogLimitReached(Uuid, u8),

    #[error("Project limit of {0} reached for this user")]
    ProjectLimitReached(u8),

    #[error("Project with id {0} already exists")]
    ProjectAlreadyExists(Uuid),

    #[error("Course with id {0} already exists")]
    CourseAlreadyExists(Uuid),

    #[error("Note with id {0} already exists")]
    NoteAlreadyExists(Uuid),

    #[error("Team with id {0} already exists")]
    TeamAlreadyExists(Uuid),

    #[error("Course with id {0} with user id {1} in project {2:?} not found")]
    CourseNotFound(Uuid, String, Option<Uuid>),

    #[error("Course limit reached for project {0}")]
    CourseLimitReached(Uuid),

    #[error("Note with id {0} with user id {1} in project {2} with team {3} not found")]
    NoteNotFound(Uuid, String, Uuid, Uuid),

    #[error("Plan in project {1} with user id {0} not found")]
    PlanNotFound(String, Uuid),

    #[error("Point with id {0} not found")]
    PointNotFound(Uuid),

    #[error("Ending point for project {0} not found")]
    EndPointNotFound(Uuid),

    #[error("Sharing configuration for user id {0} not found in project {1}")]
    SharingConfigNotFound(String, Uuid),

    #[error("Sharing configuration with id {0} not found")]
    ShareNotFound(Uuid),

    #[error("Team with id {0} with user id {1} in project {2} not found")]
    TeamNotFound(Uuid, String, Uuid),

    #[error("Registration deadline for project {1} exceeded: {0}")]
    DeadlineExceeded(DateTime<Utc>, Uuid),

    #[error("Maximum number of teams exceeded: {0} for project {1}")]
    TeamLimitReached(u8, Uuid),

    #[error("Missing required field {0} for team creation in project {1}")]
    MissingField(String, Uuid),

    #[error("User {0} is not authorized: {1}")]
    Unauthorized(String, String),

    #[error("Error while authorizing: {0}")]
    AuthorizationError(String),

    #[error("No team found for the given access token")]
    TeamNotFoundByToken,

    #[error("Verification resend limit exceeded ({0} attempts)")]
    VerificationResendLimitExceeded(i32),

    #[error("Team is canceled and can no longer be edited")]
    TeamCanceled,

    #[error("Missing required header: {0}")]
    MissingHeader(String),

    #[error("Edit deadline exceeded: {0}")]
    EditDeadlineExceeded(DateTime<Utc>),

    #[error(
        "Plan for project {0} is stale and must be confirmed or recomputed before sending route emails"
    )]
    PlanIsStale(Uuid),

    #[error("One or more team ids in the provided list are invalid for this project")]
    InvalidTeamIdList(InvalidTeamIdReason),

    #[error("Design with id {0} not found")]
    DesignNotFound(Uuid),

    #[error("Design image with id {0} not found")]
    DesignImageNotFound(Uuid),

    #[error("No active design is set for this project")]
    NoActiveDesign,

    #[error("Design with id {0} already exists")]
    DesignAlreadyExists(Uuid),

    #[error("Design limit reached for project {0}")]
    DesignLimitReached(Uuid),

    /// The image id is already used for an image with different content.
    #[error("Design image with id {0} already exists with different content")]
    DesignImageAlreadyExists(Uuid),

    #[error("Design image limit reached for project {0}")]
    DesignImageLimitReached(Uuid),

    #[error("Design image storage limit reached for project {0}")]
    DesignImageStorageLimitReached(Uuid),

    #[error("Design image with id {0} is still used by a design")]
    DesignImageInUse(Uuid),

    /// The request is syntactically broken (400), as opposed to
    /// `UnprocessableEntity` (well-formed but violates the rules, 422).
    #[error("{0}")]
    BadRequest(String),

    #[error("{0}")]
    UnprocessableEntity(String),

    #[error("The request body is too large")]
    PayloadTooLarge(usize),

    #[error("{0}")]
    UnsupportedMediaType(String),

    #[error("The If-Match header is required; the current ETag is returned by GET")]
    PreconditionRequired,

    #[error("The resource was modified in the meantime (If-Match does not match)")]
    PreconditionFailed,

    /// Seconds until the client may retry (`Retry-After`).
    #[error("Too many requests; retry after {0} seconds")]
    TooManyRequests(u64),

    /// A canceled team no longer gets any data, only this information.
    #[error("Team has canceled its participation; no data is available")]
    TeamCanceledNoData,

    /// No such person in that team, or the key does not fit. One answer for both, so the key
    /// cannot be guessed from the difference.
    #[error("Person not found")]
    PersonNotFound,

    /// An organiser has to accept the current terms of use (they contain the data processing
    /// agreement) before he can create a project.
    #[error("The terms of use have not been accepted")]
    TermsNotAccepted,

    /// The registration has not been admitted yet (in review, or the mail address is not
    /// confirmed although the organiser requires it): the team gets no data of other teams.
    #[error("Team has not been released yet; the plan is not available")]
    TeamNotReleased,

    #[error(transparent)]
    JsonRejection(JsonRejection),

    #[error(transparent)]
    ValidationError(ValidationErrors),

    #[error(transparent)]
    SerializationError(serde_json::Error),

    #[error(transparent)]
    DatabaseError(sqlx::Error),

    #[error("An unexpected internal error occurred: {0}")]
    InternalError(anyhow::Error),

    #[error("Missing required field: {0} for creating or updating team in project {1}")]
    MissingRequiredField(RequiredField, Uuid),

    #[error("Verification resend limit reached for team {0}")]
    VerificationResendLimitReached(Uuid),
}

/// Constructors: they create the error and log it with the relevant fields.
/// The log message is short and independent of `Display`.
impl AppError {
    pub fn address_not_found(address_id: Uuid) -> Self {
        tracing::warn!(address.id = %address_id, "Address not found");
        Self::AddressNotFound(address_id)
    }

    pub fn project_not_found(project_id: Uuid) -> Self {
        tracing::warn!(project.id = %project_id, "Project not found");
        Self::ProjectNotFound(project_id)
    }

    pub fn course_not_found(
        course_id: Uuid,
        user_id: impl Into<String>,
        project_id: Option<Uuid>,
    ) -> Self {
        let user_id = user_id.into();
        tracing::warn!(
            course.id = %course_id,
            user.id = %user_id,
            project.id = ?project_id,
            "Course not found"
        );
        Self::CourseNotFound(course_id, user_id, project_id)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        let message = message.into();
        tracing::warn!(error = %message, "Forbidden");
        Self::Forbidden(message)
    }

    pub fn audit_log_limit_reached(team_id: Uuid, max_entries: u8) -> Self {
        tracing::warn!(
            team.id = %team_id,
            max_entries = %max_entries,
            "Audit log limit reached"
        );
        Self::AuditLogLimitReached(team_id, max_entries)
    }

    pub fn project_limit_reached(max_projects: u8) -> Self {
        tracing::warn!(max_projects = %max_projects, "Project limit reached");
        Self::ProjectLimitReached(max_projects)
    }

    pub fn project_already_exists(project_id: Uuid) -> Self {
        tracing::warn!(project.id = %project_id, "Project already exists");
        Self::ProjectAlreadyExists(project_id)
    }

    pub fn course_already_exists(course_id: Uuid) -> Self {
        tracing::warn!(course.id = %course_id, "Course already exists");
        Self::CourseAlreadyExists(course_id)
    }

    pub fn note_already_exists(note_id: Uuid) -> Self {
        tracing::warn!(note.id = %note_id, "Note already exists");
        Self::NoteAlreadyExists(note_id)
    }

    pub fn team_already_exists(team_id: Uuid) -> Self {
        tracing::warn!(team.id = %team_id, "Team already exists");
        Self::TeamAlreadyExists(team_id)
    }

    pub fn course_limit_reached(project_id: Uuid) -> Self {
        tracing::warn!(project.id = %project_id, "Course limit reached");
        Self::CourseLimitReached(project_id)
    }

    pub fn note_not_found(
        note_id: Uuid,
        user_id: impl Into<String>,
        project_id: Uuid,
        team_id: Uuid,
    ) -> Self {
        let user_id = user_id.into();
        tracing::warn!(
            note.id = %note_id,
            user.id = %user_id,
            project.id = %project_id,
            team.id = %team_id,
            "Note not found"
        );
        Self::NoteNotFound(note_id, user_id, project_id, team_id)
    }

    pub fn plan_not_found(user_id: impl Into<String>, project_id: Uuid) -> Self {
        let user_id = user_id.into();
        tracing::warn!(user.id = %user_id, project.id = %project_id, "Plan not found");
        Self::PlanNotFound(user_id, project_id)
    }

    pub fn point_not_found(point_id: Uuid) -> Self {
        tracing::warn!(point.id = %point_id, "Point not found");
        Self::PointNotFound(point_id)
    }

    pub fn end_point_not_found(project_id: Uuid) -> Self {
        tracing::warn!(project.id = %project_id, "Ending point not found");
        Self::EndPointNotFound(project_id)
    }

    pub fn sharing_config_not_found(user_id: impl Into<String>, project_id: Uuid) -> Self {
        let user_id = user_id.into();
        tracing::warn!(
            user.id = %user_id,
            project.id = %project_id,
            "Sharing configuration not found"
        );
        Self::SharingConfigNotFound(user_id, project_id)
    }

    pub fn share_not_found(share_id: Uuid) -> Self {
        tracing::warn!(share.id = %share_id, "Sharing configuration not found");
        Self::ShareNotFound(share_id)
    }

    pub fn team_not_found(team_id: Uuid, user_id: impl Into<String>, project_id: Uuid) -> Self {
        let user_id = user_id.into();
        tracing::warn!(
            team.id = %team_id,
            user.id = %user_id,
            project.id = %project_id,
            "Team not found"
        );
        Self::TeamNotFound(team_id, user_id, project_id)
    }

    pub fn deadline_exceeded(deadline: DateTime<Utc>, project_id: Uuid) -> Self {
        tracing::warn!(
            project.id = %project_id,
            deadline = ?deadline,
            "Registration deadline exceeded"
        );
        Self::DeadlineExceeded(deadline, project_id)
    }

    pub fn team_limit_reached(max_teams: u8, project_id: Uuid) -> Self {
        tracing::warn!(
            project.id = %project_id,
            max_teams = %max_teams,
            "Maximum number of teams exceeded"
        );
        Self::TeamLimitReached(max_teams, project_id)
    }

    pub fn missing_field(field: impl Into<String>, project_id: Uuid) -> Self {
        let field = field.into();
        tracing::warn!(
            project.id = %project_id,
            field = %field,
            "Missing required field for team creation"
        );
        Self::MissingField(field, project_id)
    }

    pub fn unauthorized(user_id: impl Into<String>, message: impl Into<String>) -> Self {
        let user_id = user_id.into();
        let message = message.into();
        tracing::warn!(
            user.id = %user_id,
            message = %message,
            "User is not authorized"
        );
        Self::Unauthorized(user_id, message)
    }

    pub fn authorization_error(message: impl Into<String>) -> Self {
        let message = message.into();
        tracing::warn!(error = %message, "Authorization error occurred");
        Self::AuthorizationError(message)
    }

    pub fn team_not_found_by_token() -> Self {
        tracing::warn!("Team not found for given access token");
        Self::TeamNotFoundByToken
    }

    pub fn verification_resend_limit_exceeded(attempts: i32) -> Self {
        tracing::warn!(attempts = %attempts, "Verification resend limit exceeded");
        Self::VerificationResendLimitExceeded(attempts)
    }

    pub fn team_canceled() -> Self {
        tracing::warn!("Attempted to edit a canceled team");
        Self::TeamCanceled
    }

    pub fn missing_header(header: impl Into<String>) -> Self {
        let header = header.into();
        tracing::warn!(header = %header, "Missing required header");
        Self::MissingHeader(header)
    }

    pub fn edit_deadline_exceeded(deadline: DateTime<Utc>) -> Self {
        tracing::warn!(deadline = ?deadline, "Edit deadline exceeded");
        Self::EditDeadlineExceeded(deadline)
    }

    pub fn plan_is_stale(project_id: Uuid) -> Self {
        tracing::warn!(
            project.id = %project_id,
            "Attempted to send route mails with a stale plan"
        );
        Self::PlanIsStale(project_id)
    }

    pub fn invalid_team_id_list(reason: InvalidTeamIdReason) -> Self {
        tracing::warn!(
            reason = %reason,
            "One or more team ids in the provided list are invalid for this project"
        );
        Self::InvalidTeamIdList(reason)
    }

    pub fn missing_required_field(required_field: RequiredField, project_id: Uuid) -> Self {
        tracing::warn!(
            project.id = %project_id,
            required_field = %required_field,
            "Required field is missing while updating or creating team"
        );
        Self::MissingRequiredField(required_field, project_id)
    }

    pub fn verification_resend_limit_reached(team_id: Uuid) -> Self {
        tracing::warn!(
            team.id = %team_id,
            "Verification resend limit reached for team"
        );
        Self::VerificationResendLimitReached(team_id)
    }

    pub fn design_not_found(design_id: Uuid) -> Self {
        tracing::warn!(design.id = %design_id, "Design not found");
        Self::DesignNotFound(design_id)
    }

    pub fn design_image_not_found(image_id: Uuid) -> Self {
        tracing::warn!(design_image.id = %image_id, "Design image not found");
        Self::DesignImageNotFound(image_id)
    }

    pub fn no_active_design() -> Self {
        tracing::warn!("No active design for project");
        Self::NoActiveDesign
    }

    pub fn design_already_exists(design_id: Uuid) -> Self {
        tracing::warn!(design.id = %design_id, "Design already exists");
        Self::DesignAlreadyExists(design_id)
    }

    pub fn design_limit_reached(project_id: Uuid) -> Self {
        tracing::warn!(project.id = %project_id, "Design limit reached");
        Self::DesignLimitReached(project_id)
    }

    pub fn design_image_already_exists(image_id: Uuid) -> Self {
        tracing::warn!(design_image.id = %image_id, "Design image already exists with different content");
        Self::DesignImageAlreadyExists(image_id)
    }

    pub fn design_image_limit_reached(project_id: Uuid) -> Self {
        tracing::warn!(project.id = %project_id, "Design image limit reached");
        Self::DesignImageLimitReached(project_id)
    }

    pub fn design_image_storage_limit_reached(project_id: Uuid) -> Self {
        tracing::warn!(project.id = %project_id, "Design image storage limit reached");
        Self::DesignImageStorageLimitReached(project_id)
    }

    pub fn design_image_in_use(image_id: Uuid) -> Self {
        tracing::warn!(design_image.id = %image_id, "Design image is still in use");
        Self::DesignImageInUse(image_id)
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        let message = message.into();
        tracing::warn!(error = %message, "Bad request");
        Self::BadRequest(message)
    }

    pub fn unprocessable(message: impl Into<String>) -> Self {
        let message = message.into();
        tracing::warn!(error = %message, "Unprocessable entity");
        Self::UnprocessableEntity(message)
    }

    pub fn payload_too_large(limit: usize) -> Self {
        tracing::warn!(limit = limit, "Payload too large");
        Self::PayloadTooLarge(limit)
    }

    pub fn unsupported_media_type(message: impl Into<String>) -> Self {
        let message = message.into();
        tracing::warn!(error = %message, "Unsupported media type");
        Self::UnsupportedMediaType(message)
    }

    pub fn precondition_required() -> Self {
        tracing::warn!("If-Match header missing");
        Self::PreconditionRequired
    }

    pub fn precondition_failed() -> Self {
        tracing::warn!("If-Match does not match the current revision");
        Self::PreconditionFailed
    }

    pub fn too_many_requests(retry_after_secs: u64) -> Self {
        tracing::warn!(retry_after_secs = retry_after_secs, "Rate limit exceeded");
        crate::telemetry::metrics::metrics()
            .rate_limited
            .add(1, &[opentelemetry::KeyValue::new("scope", "application")]);
        Self::TooManyRequests(retry_after_secs)
    }

    pub fn team_canceled_no_data() -> Self {
        tracing::warn!("Canceled team requested data");
        Self::TeamCanceledNoData
    }

    pub fn person_not_found() -> Self {
        Self::PersonNotFound
    }

    pub fn terms_not_accepted() -> Self {
        tracing::warn!("Project creation without accepted terms of use");
        Self::TermsNotAccepted
    }

    pub fn team_not_released() -> Self {
        tracing::warn!("Team that is not released requested the plan");
        Self::TeamNotReleased
    }

    pub fn internal_error(error: anyhow::Error) -> Self {
        tracing::error!(error = %error, "An internal error occurred");
        Self::InternalError(error)
    }

    fn status_code(&self) -> StatusCode {
        match self {
            Self::DeadlineExceeded(..)
            | Self::TeamLimitReached(..)
            | Self::MissingField(..)
            | Self::CourseLimitReached(_)
            | Self::DesignLimitReached(_)
            | Self::DesignImageLimitReached(_)
            | Self::DesignImageStorageLimitReached(_)
            | Self::ProjectLimitReached(_)
            | Self::ValidationError(_)
            | Self::JsonRejection(_)
            | Self::VerificationResendLimitExceeded(_)
            | Self::EditDeadlineExceeded(_)
            | Self::MissingHeader(_)
            | Self::BadRequest(_)
            | Self::InvalidTeamIdList(_)
            | Self::MissingRequiredField(..) => StatusCode::BAD_REQUEST,

            Self::AddressNotFound(_)
            | Self::ProjectNotFound(_)
            | Self::CourseNotFound(..)
            | Self::PlanNotFound(..)
            | Self::DesignNotFound(_)
            | Self::DesignImageNotFound(_)
            | Self::NoActiveDesign
            | Self::PointNotFound(_)
            | Self::EndPointNotFound(_)
            | Self::TeamNotFound(..)
            | Self::NoteNotFound(..)
            | Self::SharingConfigNotFound(..)
            | Self::ShareNotFound(_)
            | Self::TeamNotFoundByToken
            | Self::PersonNotFound => StatusCode::NOT_FOUND,

            // No free connection in time / database gone: the caller should
            // try again later. That is not an internal bug (500) but overload.
            Self::DatabaseError(sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed) => {
                StatusCode::SERVICE_UNAVAILABLE
            }

            Self::DatabaseError(_) | Self::InternalError(_) | Self::SerializationError(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }

            Self::Unauthorized(..) | Self::AuthorizationError(_) => StatusCode::UNAUTHORIZED,

            Self::Forbidden(_) | Self::TeamNotReleased | Self::TermsNotAccepted => {
                StatusCode::FORBIDDEN
            }

            Self::UnprocessableEntity(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::PayloadTooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            Self::UnsupportedMediaType(_) => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::PreconditionRequired => StatusCode::PRECONDITION_REQUIRED,
            Self::PreconditionFailed => StatusCode::PRECONDITION_FAILED,
            Self::TooManyRequests(_) => StatusCode::TOO_MANY_REQUESTS,

            Self::TeamCanceled
            | Self::TeamCanceledNoData
            | Self::PlanIsStale(_)
            | Self::AuditLogLimitReached(..)
            | Self::ProjectAlreadyExists(_)
            | Self::CourseAlreadyExists(_)
            | Self::DesignAlreadyExists(_)
            | Self::DesignImageAlreadyExists(_)
            | Self::DesignImageInUse(_)
            | Self::NoteAlreadyExists(_)
            | Self::TeamAlreadyExists(_)
            | Self::VerificationResendLimitReached(_) => StatusCode::CONFLICT,
        }
    }
}

// `?` conversions also log when the error is created.

impl From<JsonRejection> for AppError {
    fn from(rejection: JsonRejection) -> Self {
        tracing::warn!(error = %rejection, "Failed to parse JSON input");
        Self::JsonRejection(rejection)
    }
}

impl From<ValidationErrors> for AppError {
    fn from(errors: ValidationErrors) -> Self {
        tracing::warn!(errors = ?errors.field_errors(), "Validation errors for input");
        Self::ValidationError(errors)
    }
}

impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> Self {
        tracing::error!(error = %error, "A serialization error occurred");
        Self::SerializationError(error)
    }
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        tracing::error!(error = %error, "A database error occurred");
        Self::DatabaseError(error)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status_code();
        let error_message = if status.is_server_error() {
            "Internal Server Error".to_string()
        } else {
            self.to_string()
        };

        let retry_after = match &self {
            Self::TooManyRequests(secs) => Some(*secs),
            Self::DatabaseError(sqlx::Error::PoolTimedOut) => Some(2),
            _ => None,
        };

        let mut response = (status, Json(json!({ "error": error_message }))).into_response();
        if let Some(secs) = retry_after {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(secs.max(1)));
        }
        response
    }
}
