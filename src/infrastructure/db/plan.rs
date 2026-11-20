use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::prelude::FromRow;
use sqlx::types::Json;
use uuid::Uuid;

use crate::domain::plan::{Hosting, Plan};
use crate::error::AppError;

// ========================================
// Plan
// ========================================

pub struct PlanRepository;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HostingEntity {
    name: Uuid,
    host: Uuid,
    guest_list: Vec<Uuid>,
}

impl HostingEntity {
    fn to_domain(&self) -> Hosting {
        Hosting {
            name: self.name,
            host: self.host,
            guest_list: self.guest_list.clone(),
        }
    }

    fn from_domain(hosting: &Hosting) -> Self {
        HostingEntity {
            name: hosting.name,
            host: hosting.host,
            guest_list: hosting.guest_list.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PlanDataEntity {
    hosting_list: Vec<HostingEntity>,
}

impl PlanDataEntity {
    fn to_domain(&self) -> Vec<Hosting> {
        self.hosting_list
            .iter()
            .map(HostingEntity::to_domain)
            .collect()
    }

    fn from_domain(plan: &Plan) -> Self {
        PlanDataEntity {
            hosting_list: plan
                .hosting_list
                .iter()
                .map(HostingEntity::from_domain)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, FromRow)]
struct PlanEntity {
    id: Uuid,
    data: Json<PlanDataEntity>,
    stale_at: Option<DateTime<Utc>>,
}

impl PlanEntity {
    fn to_domain(self) -> Plan {
        Plan {
            id: self.id,
            hosting_list: self.data.to_domain(),
            stale_at: self.stale_at,
        }
    }

    fn from_domain(plan: &Plan) -> Self {
        PlanEntity {
            id: plan.id,
            data: Json(PlanDataEntity::from_domain(plan)),
            stale_at: plan.stale_at,
        }
    }
}

impl PlanRepository {
    #[tracing::instrument(skip(self, executor, data))]
    pub async fn upsert<'e, E>(
        &self,
        executor: E,
        data: &Plan,
        user_id: &str,
    ) -> Result<(), AppError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Postgres>,
    {
        let plan_entity = PlanEntity::from_domain(data);

        let affected = sqlx::query(
            r#"
        INSERT INTO plan (id, data, stale_at)
        SELECT $1, $2, $3
        FROM project
        WHERE id = $1 AND user_id = $4
        ON CONFLICT (id) DO UPDATE
        SET 
            data = EXCLUDED.data,
            stale_at = EXCLUDED.stale_at
        "#,
        )
        .bind(plan_entity.id)
        .bind(Json(&plan_entity.data))
        .bind(plan_entity.stale_at)
        .bind(user_id)
        .execute(executor)
        .await
        .map_err(AppError::from)?
        .rows_affected();

        if affected == 0 {
            return Err(AppError::project_not_found(plan_entity.id));
        }

        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn select<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        user_id: &str,
    ) -> Result<Plan, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_as::<_, PlanEntity>(
            r#"
        SELECT p.id, p.data, p.stale_at
        FROM plan p
        WHERE id = $1
        AND EXISTS (
              SELECT 1 FROM project
              WHERE id = $1 AND user_id = $2
          ) 
        "#,
        )
        .bind(id_filter)
        .bind(user_id)
        .fetch_one(executor)
        .await
        .map_err(|e| match e {
            sqlx::Error::RowNotFound => AppError::plan_not_found(user_id, *id_filter),
            other => AppError::from(other),
        })
        .map(|row| row.to_domain())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn select_unsafe<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
    ) -> Result<Option<Plan>, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_as::<_, PlanEntity>(
            r#"
        SELECT p.id, p.data, p.stale_at
        FROM plan p
        WHERE id = $1
        "#,
        )
        .bind(id_filter)
        .fetch_optional(executor)
        .await
        .map_err(AppError::from)
        .map(|opt| opt.map(PlanEntity::to_domain))
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn delete<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        user_id: &str,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let affected = sqlx::query(
            "DELETE FROM plan WHERE id = $1  
            AND EXISTS (
              SELECT 1 FROM project
              WHERE id = $1 AND user_id = $2
          )",
        )
        .bind(id_filter)
        .bind(user_id)
        .execute(executor)
        .await
        .map_err(AppError::from)?
        .rows_affected();

        if affected == 0 {
            return Err(AppError::plan_not_found(user_id, *id_filter));
        }
        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn mark_not_stale<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        user_id: &str,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let affected = sqlx::query(
            r#"
        UPDATE plan
        SET stale_at = NULL
        WHERE id = $1
          AND EXISTS (
              SELECT 1 FROM project
              WHERE id = $1 AND user_id = $2
          )
        "#,
        )
        .bind(id_filter)
        .bind(user_id)
        .execute(executor)
        .await
        .map_err(AppError::from)?
        .rows_affected();

        if affected == 0 {
            return Err(AppError::plan_not_found(user_id, *id_filter));
        }

        Ok(())
    }

    #[tracing::instrument(skip(self, executor))]
    pub async fn mark_stale_if_not_set_unsafe<'e, E>(
        &self,
        executor: E,
        id_filter: &Uuid,
        time: &DateTime<Utc>,
    ) -> Result<(), AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        let res = sqlx::query(
            r#"
        UPDATE plan
        SET stale_at = $1
        WHERE id = $2 AND stale_at IS NULL
        "#,
        )
        .bind(time)
        .bind(id_filter)
        .execute(executor)
        .await;

        match res {
            Ok(_) => Ok(()),
            Err(sqlx::Error::RowNotFound) => {
                tracing::info!(project.id=%id_filter,"Plan is already stale");
                Ok(())
            }
            Err(e) => Err(AppError::from(e)),
        }
    }
}
