//! Persistence of schedule designs and their uploaded images.
//!
//! Every method takes the connection of a transaction. Callers lock the
//! project row first (`ProjectRepository::lock_for_owner`), which serializes
//! all design writes of one project and makes quota checks race free.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Json;
use uuid::Uuid;

use crate::domain::design::{
    Design, DesignImageData, DesignImageMeta, DesignMeta, Element, ImageEntry, StoredDesign,
};
use crate::error::AppError;
use crate::infrastructure::image_codec::ProcessedImage;

// ---------------------------------------------------------------------------
// Designs
// ---------------------------------------------------------------------------

pub struct DesignRepository;

/// The JSONB document of a design (everything that is not a column).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DesignDataEntity {
    background_color: String,
    background_image: Option<Uuid>,
    elements: Vec<Element>,
    images: Vec<ImageEntry>,
}

impl DesignDataEntity {
    fn from_domain(design: &Design) -> Self {
        DesignDataEntity {
            background_color: design.background_color.clone(),
            background_image: design.background_image,
            elements: design.elements.clone(),
            images: design.images.clone(),
        }
    }
}

#[derive(Debug, sqlx::FromRow)]
struct DesignEntity {
    id: Uuid,
    project_id: Uuid,
    name: String,
    ratio: f64,
    doc: Json<DesignDataEntity>,
    revision: i64,
}

impl DesignEntity {
    fn to_domain(self) -> StoredDesign {
        let data = self.doc.0;
        StoredDesign {
            revision: self.revision,
            design: Design {
                id: self.id,
                project_id: self.project_id,
                name: self.name,
                ratio: self.ratio,
                background_color: data.background_color,
                background_image: data.background_image,
                elements: data.elements,
                images: data.images,
            },
        }
    }
}

#[derive(Debug, sqlx::FromRow)]
struct DesignMetaEntity {
    id: Uuid,
    name: String,
    ratio: f64,
    revision: i64,
    updated_at: DateTime<Utc>,
    approx_bytes: i32,
    is_active: bool,
}

impl DesignMetaEntity {
    fn to_domain(self) -> DesignMeta {
        DesignMeta {
            id: self.id,
            name: self.name,
            ratio: self.ratio,
            revision: self.revision,
            updated_at: self.updated_at,
            approx_bytes: self.approx_bytes,
            is_active: self.is_active,
        }
    }
}

impl DesignRepository {
    #[tracing::instrument(skip(self, conn))]
    pub async fn select_list(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
    ) -> Result<Vec<DesignMeta>, AppError> {
        Ok(sqlx::query_as::<_, DesignMetaEntity>(
            "SELECT id, name, ratio, revision, updated_at, approx_bytes, is_active
             FROM design WHERE project_id = $1
             ORDER BY created_at, id",
        )
        .bind(project_id)
        .fetch_all(conn)
        .await
        .map_err(AppError::from)?
        .into_iter()
        .map(DesignMetaEntity::to_domain)
        .collect())
    }

    #[tracing::instrument(skip(self, conn))]
    pub async fn count(&self, conn: &mut PgConnection, project_id: &Uuid) -> Result<i64, AppError> {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM design WHERE project_id = $1")
            .bind(project_id)
            .fetch_one(conn)
            .await
            .map_err(AppError::from)
    }

    /// Inserts a new design with revision 1. `DesignAlreadyExists` if the id is
    /// already used in this project.
    #[tracing::instrument(skip(self, conn, design))]
    pub async fn insert(&self, conn: &mut PgConnection, design: &Design) -> Result<(), AppError> {
        let data = DesignDataEntity::from_domain(design);
        let approx_bytes = approx_size(&data)?;
        let result = sqlx::query(
            "INSERT INTO design (id, project_id, name, ratio, doc, approx_bytes)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(design.id)
        .bind(design.project_id)
        .bind(&design.name)
        .bind(design.ratio)
        .bind(Json(&data))
        .bind(approx_bytes)
        .execute(conn)
        .await;

        match result {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(db_err)) if db_err.code().as_deref() == Some("23505") => {
                Err(AppError::design_already_exists(design.id))
            }
            Err(e) => Err(AppError::from(e)),
        }
    }

    #[tracing::instrument(skip(self, conn))]
    pub async fn select(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        design_id: &Uuid,
    ) -> Result<StoredDesign, AppError> {
        sqlx::query_as::<_, DesignEntity>(
            "SELECT id, project_id, name, ratio, doc, revision
             FROM design WHERE id = $1 AND project_id = $2",
        )
        .bind(design_id)
        .bind(project_id)
        .fetch_optional(conn)
        .await
        .map_err(AppError::from)?
        .map(DesignEntity::to_domain)
        .ok_or_else(|| AppError::design_not_found(*design_id))
    }

    /// Whether the project has an active design (what the participants' plan is drawn with).
    pub async fn has_active<'e, E>(&self, executor: E, project_id: &Uuid) -> Result<bool, AppError>
    where
        E: sqlx::PgExecutor<'e>,
    {
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM design WHERE project_id = $1 AND is_active)",
        )
        .bind(project_id)
        .fetch_one(executor)
        .await
        .map_err(AppError::from)
    }

    /// The ACTIVE design of the project, if there is one.
    #[tracing::instrument(skip(self, conn))]
    pub async fn select_active(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
    ) -> Result<Option<StoredDesign>, AppError> {
        Ok(sqlx::query_as::<_, DesignEntity>(
            "SELECT id, project_id, name, ratio, doc, revision
             FROM design WHERE project_id = $1 AND is_active",
        )
        .bind(project_id)
        .fetch_optional(conn)
        .await
        .map_err(AppError::from)?
        .map(DesignEntity::to_domain))
    }

    /// Locks the design row and returns its current revision.
    #[tracing::instrument(skip(self, conn))]
    pub async fn select_revision_for_update(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        design_id: &Uuid,
    ) -> Result<i64, AppError> {
        sqlx::query_scalar::<_, i64>(
            "SELECT revision FROM design WHERE id = $1 AND project_id = $2 FOR UPDATE",
        )
        .bind(design_id)
        .bind(project_id)
        .fetch_optional(conn)
        .await
        .map_err(AppError::from)?
        .ok_or_else(|| AppError::design_not_found(*design_id))
    }

    /// Replaces the design and returns the new revision.
    #[tracing::instrument(skip(self, conn, design))]
    pub async fn update(&self, conn: &mut PgConnection, design: &Design) -> Result<i64, AppError> {
        let data = DesignDataEntity::from_domain(design);
        let approx_bytes = approx_size(&data)?;
        sqlx::query_scalar::<_, i64>(
            "UPDATE design
             SET name = $3, ratio = $4, doc = $5, approx_bytes = $6,
                 revision = revision + 1, updated_at = now()
             WHERE id = $1 AND project_id = $2
             RETURNING revision",
        )
        .bind(design.id)
        .bind(design.project_id)
        .bind(&design.name)
        .bind(design.ratio)
        .bind(Json(&data))
        .bind(approx_bytes)
        .fetch_one(conn)
        .await
        .map_err(AppError::from)
    }

    /// Deletes a design (its references vanish by cascade) and returns the ids
    /// of the images it referenced, so the caller can drop orphans.
    #[tracing::instrument(skip(self, conn))]
    pub async fn delete(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        design_id: &Uuid,
    ) -> Result<Vec<Uuid>, AppError> {
        let referenced = sqlx::query_scalar::<_, Uuid>(
            "SELECT image_id FROM design_image_ref WHERE design_id = $1 AND project_id = $2",
        )
        .bind(design_id)
        .bind(project_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(AppError::from)?;

        let affected = sqlx::query("DELETE FROM design WHERE id = $1 AND project_id = $2")
            .bind(design_id)
            .bind(project_id)
            .execute(conn)
            .await
            .map_err(AppError::from)?
            .rows_affected();

        if affected == 0 {
            return Err(AppError::design_not_found(*design_id));
        }
        Ok(referenced)
    }

    /// Makes `design_id` the only active design of the project, or none.
    #[tracing::instrument(skip(self, conn))]
    pub async fn set_active(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        design_id: Option<&Uuid>,
    ) -> Result<(), AppError> {
        sqlx::query("UPDATE design SET is_active = false WHERE project_id = $1 AND is_active")
            .bind(project_id)
            .execute(&mut *conn)
            .await
            .map_err(AppError::from)?;
        if let Some(id) = design_id {
            sqlx::query("UPDATE design SET is_active = true WHERE id = $1 AND project_id = $2")
                .bind(id)
                .bind(project_id)
                .execute(conn)
                .await
                .map_err(AppError::from)?;
        }
        Ok(())
    }

    /// Replaces the image references of a design. Returns the ids that were
    /// referenced before but are not any more.
    #[tracing::instrument(skip(self, conn, image_ids))]
    pub async fn replace_image_refs(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        design_id: &Uuid,
        image_ids: &[Uuid],
    ) -> Result<Vec<Uuid>, AppError> {
        let old = sqlx::query_scalar::<_, Uuid>(
            "SELECT image_id FROM design_image_ref WHERE design_id = $1",
        )
        .bind(design_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(AppError::from)?;

        sqlx::query("DELETE FROM design_image_ref WHERE design_id = $1")
            .bind(design_id)
            .execute(&mut *conn)
            .await
            .map_err(AppError::from)?;

        if !image_ids.is_empty() {
            sqlx::query(
                "INSERT INTO design_image_ref (design_id, project_id, image_id)
                 SELECT $1, $2, x FROM UNNEST($3::uuid[]) AS x",
            )
            .bind(design_id)
            .bind(project_id)
            .bind(image_ids)
            .execute(&mut *conn)
            .await
            .map_err(AppError::from)?;
        }

        Ok(old
            .into_iter()
            .filter(|id| !image_ids.contains(id))
            .collect())
    }
}

fn approx_size(data: &DesignDataEntity) -> Result<i32, AppError> {
    let bytes = serde_json::to_vec(data).map_err(AppError::from)?;
    Ok(bytes.len() as i32)
}

// ---------------------------------------------------------------------------
// Design images
// ---------------------------------------------------------------------------

pub struct DesignImageRepository;

#[derive(Debug, sqlx::FromRow)]
struct DesignImageMetaEntity {
    id: Uuid,
    content_type: String,
    width: i32,
    height: i32,
    bytes: i32,
    sha256: String,
}

impl DesignImageMetaEntity {
    fn to_domain(self) -> DesignImageMeta {
        DesignImageMeta {
            id: self.id,
            content_type: self.content_type,
            width: self.width,
            height: self.height,
            bytes: self.bytes,
            sha256: self.sha256,
        }
    }
}

#[derive(Debug, sqlx::FromRow)]
struct ExistingImageEntity {
    id: Uuid,
    content_type: String,
    width: i32,
    height: i32,
    bytes: i32,
    sha256: String,
    source_sha256: String,
}

/// An existing upload together with the hash of the original upload bytes.
#[derive(Debug)]
pub struct ExistingImage {
    pub meta: DesignImageMeta,
    pub source_sha256: String,
}

#[derive(Debug, sqlx::FromRow)]
struct DesignImageDataEntity {
    content_type: String,
    data: Vec<u8>,
    sha256: String,
}

impl DesignImageDataEntity {
    fn to_domain(self) -> DesignImageData {
        DesignImageData {
            content_type: self.content_type,
            data: self.data,
            sha256: self.sha256,
        }
    }
}

impl DesignImageRepository {
    /// Number of stored images and their total size in bytes.
    #[tracing::instrument(skip(self, conn))]
    pub async fn usage(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
    ) -> Result<(i64, i64), AppError> {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT COUNT(*), COALESCE(SUM(bytes), 0)::bigint
             FROM design_image WHERE project_id = $1",
        )
        .bind(project_id)
        .fetch_one(conn)
        .await
        .map_err(AppError::from)
    }

    #[tracing::instrument(skip(self, conn))]
    pub async fn find(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        image_id: &Uuid,
    ) -> Result<Option<ExistingImage>, AppError> {
        Ok(sqlx::query_as::<_, ExistingImageEntity>(
            "SELECT id, content_type, width, height, bytes, sha256, source_sha256
             FROM design_image WHERE project_id = $1 AND id = $2",
        )
        .bind(project_id)
        .bind(image_id)
        .fetch_optional(conn)
        .await
        .map_err(AppError::from)?
        .map(|r| ExistingImage {
            source_sha256: r.source_sha256.clone(),
            meta: DesignImageMeta {
                id: r.id,
                content_type: r.content_type,
                width: r.width,
                height: r.height,
                bytes: r.bytes,
                sha256: r.sha256,
            },
        }))
    }

    /// Metadata of the given images of the project (no image data).
    #[tracing::instrument(skip(self, conn, ids))]
    pub async fn select_metas(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        ids: &[Uuid],
    ) -> Result<Vec<DesignImageMeta>, AppError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        Ok(sqlx::query_as::<_, DesignImageMetaEntity>(
            "SELECT id, content_type, width, height, bytes, sha256
             FROM design_image WHERE project_id = $1 AND id = ANY($2)",
        )
        .bind(project_id)
        .bind(ids)
        .fetch_all(conn)
        .await
        .map_err(AppError::from)?
        .into_iter()
        .map(DesignImageMetaEntity::to_domain)
        .collect())
    }

    /// Returns how many of the given images exist in this project and holds a
    /// share lock on them, so they cannot be deleted before the transaction
    /// ends (neither by a user nor by the garbage collector).
    #[tracing::instrument(skip(self, conn, ids))]
    pub async fn lock_existing(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        ids: &[Uuid],
    ) -> Result<usize, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let found = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM design_image
             WHERE project_id = $1 AND id = ANY($2) FOR SHARE",
        )
        .bind(project_id)
        .bind(ids)
        .fetch_all(conn)
        .await
        .map_err(AppError::from)?;
        Ok(found.len())
    }

    /// Inserts a new image. `DesignImageAlreadyExists` if the id is taken (a
    /// concurrent upload with the same id won).
    #[tracing::instrument(skip(self, conn, image))]
    pub async fn insert(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        image_id: &Uuid,
        image: &ProcessedImage,
        source_sha256: &str,
    ) -> Result<(), AppError> {
        let affected = sqlx::query(
            "INSERT INTO design_image
                 (project_id, id, content_type, width, height, bytes, sha256, source_sha256, data)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (project_id, id) DO NOTHING",
        )
        .bind(project_id)
        .bind(image_id)
        .bind(image.content_type)
        .bind(image.width as i32)
        .bind(image.height as i32)
        .bind(image.data.len() as i32)
        .bind(&image.sha256)
        .bind(source_sha256)
        .bind(&image.data)
        .execute(conn)
        .await
        .map_err(AppError::from)?
        .rows_affected();
        if affected == 1 {
            Ok(())
        } else {
            Err(AppError::design_image_already_exists(*image_id))
        }
    }

    /// Image bytes for the owner (any image of the project).
    #[tracing::instrument(skip(self, conn))]
    pub async fn select_data(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        image_id: &Uuid,
    ) -> Result<DesignImageData, AppError> {
        sqlx::query_as::<_, DesignImageDataEntity>(
            "SELECT content_type, data, sha256 FROM design_image
             WHERE project_id = $1 AND id = $2",
        )
        .bind(project_id)
        .bind(image_id)
        .fetch_optional(conn)
        .await
        .map_err(AppError::from)?
        .map(DesignImageDataEntity::to_domain)
        .ok_or_else(|| AppError::design_image_not_found(*image_id))
    }

    /// Image bytes for participants: only images referenced by the ACTIVE
    /// design of the project.
    #[tracing::instrument(skip(self, conn))]
    pub async fn select_data_of_active_design(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        image_id: &Uuid,
    ) -> Result<DesignImageData, AppError> {
        sqlx::query_as::<_, DesignImageDataEntity>(
            "SELECT i.content_type, i.data, i.sha256
             FROM design_image i
             JOIN design_image_ref r ON r.project_id = i.project_id AND r.image_id = i.id
             JOIN design d ON d.id = r.design_id AND d.project_id = i.project_id
             WHERE i.project_id = $1 AND i.id = $2 AND d.is_active",
        )
        .bind(project_id)
        .bind(image_id)
        .fetch_optional(conn)
        .await
        .map_err(AppError::from)?
        .map(DesignImageDataEntity::to_domain)
        .ok_or_else(|| AppError::design_image_not_found(*image_id))
    }

    #[tracing::instrument(skip(self, conn))]
    pub async fn exists(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        image_id: &Uuid,
    ) -> Result<bool, AppError> {
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM design_image WHERE project_id = $1 AND id = $2)",
        )
        .bind(project_id)
        .bind(image_id)
        .fetch_one(conn)
        .await
        .map_err(AppError::from)
    }

    /// Deletes the given images unless some design still references them.
    /// Returns the number of deleted images.
    #[tracing::instrument(skip(self, conn, ids))]
    pub async fn delete_unreferenced(
        &self,
        conn: &mut PgConnection,
        project_id: &Uuid,
        ids: &[Uuid],
    ) -> Result<u64, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        sqlx::query(
            "DELETE FROM design_image i
             WHERE i.project_id = $1 AND i.id = ANY($2)
               AND NOT EXISTS (
                   SELECT 1 FROM design_image_ref r
                   WHERE r.project_id = i.project_id AND r.image_id = i.id
               )",
        )
        .bind(project_id)
        .bind(ids)
        .execute(conn)
        .await
        .map_err(AppError::from)
        .map(|r| r.rows_affected())
    }

    /// Garbage collection: deletes uploads that no design references and that
    /// are older than `max_age_hours`. Rows locked by a running transaction
    /// are skipped.
    #[tracing::instrument(skip(self, conn))]
    pub async fn delete_orphans(
        &self,
        conn: &mut PgConnection,
        max_age_hours: i32,
    ) -> Result<u64, AppError> {
        sqlx::query(
            "DELETE FROM design_image
             WHERE (project_id, id) IN (
                 SELECT i.project_id, i.id FROM design_image i
                 WHERE i.created_at < now() - make_interval(hours => $1)
                   AND NOT EXISTS (
                       SELECT 1 FROM design_image_ref r
                       WHERE r.project_id = i.project_id AND r.image_id = i.id
                   )
                 FOR UPDATE OF i SKIP LOCKED
             )",
        )
        .bind(max_age_hours)
        .execute(conn)
        .await
        .map_err(AppError::from)
        .map(|r| r.rows_affected())
    }
}
