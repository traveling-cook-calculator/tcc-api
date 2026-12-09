use sqlx::prelude::FromRow;
use uuid::Uuid;

use crate::{
    domain::team::{RequiredField, ShareLanguage, ShareTeamConfig},
    error::AppError,
};

pub struct ShareRepository;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "required_field", rename_all = "snake_case")]
enum RequiredFieldEntity {
    Mail,
    Phone,
    Members,
    Diets,
}

impl RequiredFieldEntity {
    fn from_domain(field: &RequiredField) -> Self {
        match field {
            RequiredField::Mail => Self::Mail,
            RequiredField::Phone => Self::Phone,
            RequiredField::Members => Self::Members,
            RequiredField::Diets => Self::Diets,
        }
    }

    fn to_domain(self) -> RequiredField {
        match self {
            Self::Mail => RequiredField::Mail,
            Self::Phone => RequiredField::Phone,
            Self::Members => RequiredField::Members,
            Self::Diets => RequiredField::Diets,
        }
    }
}

/// The database enum `share_language`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "share_language", rename_all = "snake_case")]
enum ShareLanguageEntity {
    De,
    En,
}

impl ShareLanguageEntity {
    fn from_domain(language: ShareLanguage) -> Self {
        match language {
            ShareLanguage::De => Self::De,
            ShareLanguage::En => Self::En,
        }
    }

    fn to_domain(self) -> ShareLanguage {
        match self {
            Self::De => ShareLanguage::De,
            Self::En => ShareLanguage::En,
        }
    }
}

#[derive(Debug, Clone, FromRow)]
struct ShareTeamConfigEntity {
    created: chrono::DateTime<chrono::Utc>,
    invite_text: String,
    default_language: ShareLanguageEntity,
    require_email_verification: bool,
    default_needs_check: bool,
    allowed_fields: Option<Vec<Option<RequiredFieldEntity>>>,
    required_fields: Option<Vec<Option<RequiredFieldEntity>>>,
    max_teams: Option<i32>,
    registration_deadline: Option<chrono::DateTime<chrono::Utc>>,
    edit_deadline: Option<chrono::DateTime<chrono::Utc>>,
    review_trigger_fields: Option<Vec<Option<RequiredFieldEntity>>>,
    notify_admin_on_review: bool,
    notify_admin_on_create: bool,
    notify_admin_on_cancel: bool,
    organizer_name: String,
    organizer_email: String,
    organizer_address: Option<String>,
    require_adult: bool,
}

fn fields_to_domain(fields: &Option<Vec<Option<RequiredFieldEntity>>>) -> Vec<RequiredField> {
    fields
        .as_ref()
        .map(|fields| {
            fields
                .iter()
                .filter_map(|field| field.as_ref().map(|field| field.to_domain()))
                .collect()
        })
        .unwrap_or_default()
}

impl ShareTeamConfigEntity {
    fn from_domain(share: &ShareTeamConfig) -> Self {
        ShareTeamConfigEntity {
            created: share.created,
            invite_text: share.invite_text.clone(),
            default_language: ShareLanguageEntity::from_domain(share.default_language),
            require_email_verification: share.require_email_verification,
            default_needs_check: share.default_needs_check,
            allowed_fields: Some(
                share
                    .allowed_fields
                    .iter()
                    .map(|field| Some(RequiredFieldEntity::from_domain(field)))
                    .collect(),
            ),
            required_fields: Some(
                share
                    .required_fields
                    .iter()
                    .map(|field| Some(RequiredFieldEntity::from_domain(field)))
                    .collect(),
            ),
            max_teams: share.max_teams.map(|max_teams| max_teams as i32),
            registration_deadline: share.registration_deadline,
            edit_deadline: share.edit_deadline,
            review_trigger_fields: Some(
                share
                    .review_trigger_fields
                    .iter()
                    .map(|field| Some(RequiredFieldEntity::from_domain(field)))
                    .collect(),
            ),
            notify_admin_on_review: share.notify_admin_on_review,
            notify_admin_on_create: share.notify_admin_on_create,
            notify_admin_on_cancel: share.notify_admin_on_cancel,
            organizer_name: share.organizer_name.clone(),
            organizer_email: share.organizer_email.clone(),
            organizer_address: share.organizer_address.clone(),
            require_adult: share.require_adult,
        }
    }

    fn to_domain(&self) -> ShareTeamConfig {
        ShareTeamConfig {
            created: self.created,
            invite_text: self.invite_text.clone(),
            default_language: self.default_language.to_domain(),
            require_email_verification: self.require_email_verification,
            default_needs_check: self.default_needs_check,
            // Rows from before `allowed_fields` existed: what was required was what was shown.
            allowed_fields: match &self.allowed_fields {
                Some(_) => fields_to_domain(&self.allowed_fields),
                None => fields_to_domain(&self.required_fields),
            },
            required_fields: fields_to_domain(&self.required_fields),
            max_teams: self.max_teams.map(|max_teams| max_teams as u8),
            registration_deadline: self.registration_deadline,
            edit_deadline: self.edit_deadline,
            review_trigger_fields: fields_to_domain(&self.review_trigger_fields),
            notify_admin_on_review: self.notify_admin_on_review,
            notify_admin_on_create: self.notify_admin_on_create,
            notify_admin_on_cancel: self.notify_admin_on_cancel,
            organizer_name: self.organizer_name.clone(),
            organizer_email: self.organizer_email.clone(),
            organizer_address: self.organizer_address.clone(),
            require_adult: self.require_adult,
        }
    }
}

impl ShareRepository {
    /// Insert-or-update by id.
    #[tracing::instrument(skip(self, executor, data))]
    pub async fn upsert<'e, E>(
        &self,
        executor: E,
        project_id: &Uuid,
        data: &ShareTeamConfig,
    ) -> Result<(), AppError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Postgres>,
    {
        let share = ShareTeamConfigEntity::from_domain(data);

        sqlx::query(
            "INSERT INTO share
                (id, created, invite_text, require_email_verification, default_needs_check,
                 required_fields, max_teams, registration_deadline, edit_deadline,
                 review_trigger_fields, notify_admin_on_review, notify_admin_on_create, notify_admin_on_cancel,
                 allowed_fields, default_language,
                 organizer_name, organizer_email, organizer_address, require_adult)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15,
                     $16, $17, $18, $19)
             ON CONFLICT (id) DO UPDATE SET
                created = EXCLUDED.created,
                invite_text = EXCLUDED.invite_text,
                require_email_verification = EXCLUDED.require_email_verification,
                default_needs_check = EXCLUDED.default_needs_check,
                required_fields = EXCLUDED.required_fields,
                max_teams = EXCLUDED.max_teams,
                registration_deadline = EXCLUDED.registration_deadline,
                edit_deadline = EXCLUDED.edit_deadline,
                review_trigger_fields = EXCLUDED.review_trigger_fields,
                notify_admin_on_review = EXCLUDED.notify_admin_on_review,
                notify_admin_on_create = EXCLUDED.notify_admin_on_create,
                notify_admin_on_cancel = EXCLUDED.notify_admin_on_cancel,
                allowed_fields = EXCLUDED.allowed_fields,
                default_language = EXCLUDED.default_language,
                organizer_name = EXCLUDED.organizer_name,
                organizer_email = EXCLUDED.organizer_email,
                organizer_address = EXCLUDED.organizer_address,
                require_adult = EXCLUDED.require_adult",
        )
        .bind(project_id)
        .bind(share.created)
        .bind(&share.invite_text)
        .bind(share.require_email_verification)
        .bind(share.default_needs_check)
        .bind(&share.required_fields)
        .bind(share.max_teams)
        .bind(share.registration_deadline)
        .bind(share.edit_deadline)
        .bind(&share.review_trigger_fields)
        .bind(share.notify_admin_on_review)
        .bind(share.notify_admin_on_create)
        .bind(share.notify_admin_on_cancel)
        .bind(&share.allowed_fields)
        .bind(share.default_language)
        .bind(&share.organizer_name)
        .bind(&share.organizer_email)
        .bind(&share.organizer_address)
        .bind(share.require_adult)
        .execute(executor)
        .await
        .map_err(AppError::from)?;

        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn select<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
    ) -> Result<ShareTeamConfig, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_as::<_, ShareTeamConfigEntity>(
            "SELECT id, created, invite_text, require_email_verification, default_needs_check,
            required_fields, max_teams, registration_deadline, edit_deadline,
            review_trigger_fields, notify_admin_on_review, notify_admin_on_create, notify_admin_on_cancel,
            allowed_fields, default_language,
            organizer_name, organizer_email, organizer_address, require_adult
            FROM share WHERE id = $1",
        )
        .bind(id_filter)
        .fetch_one(executor)
        .await
        .map_err(|error| match error {
            sqlx::Error::RowNotFound => AppError::share_not_found(*id_filter),
            other => AppError::from(other),
        })
        .map(|row| row.to_domain())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn delete<'e, E>(&self, executor: E, id_filter: &Uuid) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let affected = sqlx::query("DELETE FROM share WHERE id = $1")
            .bind(id_filter)
            .execute(executor)
            .await
            .map_err(AppError::from)?
            .rows_affected();

        if affected == 0 {
            return Err(AppError::ShareNotFound(*id_filter));
        }
        Ok(())
    }
}
