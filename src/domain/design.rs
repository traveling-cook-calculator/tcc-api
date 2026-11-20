//! Schedule design ("Laufzettel").
//!
//! The domain only knows the shape of a design. The server treats it as an
//! opaque document: it never fills placeholders and never renders anything.
//! All input rules (ranges, characters, colors, references, ...) live in the
//! API layer (`api::design`), like the rules of the other resources.
//!
//! The types derive `Serialize`/`Deserialize` because the document is stored as
//! JSONB (comparable to `domain::audit_log`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Designs per project.
pub const MAX_DESIGNS_PER_PROJECT: usize = 8;
/// Uploaded images per project (and therefore per design).
pub const MAX_UPLOADS_PER_PROJECT: usize = 12;
/// Maximum size of one (re-encoded) uploaded image.
pub const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
/// Total size of the stored images of one project.
pub const MAX_PROJECT_IMAGE_BYTES: i64 = 10 * 1024 * 1024;
/// Maximum size of a design document in a request.
pub const MAX_DESIGN_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Font {
    Inter,
    ArchivoBlack,
    Bebas,
    Playfair,
    Pacifico,
    Chewy,
    Gluten,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VAlign {
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Cover,
    Contain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconTint {
    Orange,
    Dark,
    Light,
}

/// What to show when a placeholder has no value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    Hide,
    Empty,
    Text(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextElement {
    pub text: String,
    pub font: Font,
    pub size: f64,
    pub color: String,
    pub bold: bool,
    pub italic: bool,
    pub uppercase: bool,
    pub align: Align,
    pub valign: VAlign,
    pub line_height: f64,
    pub letter_spacing: f64,
    pub missing: Missing,
    pub icon_tint: IconTint,
    pub shrink: bool,
    pub block_gap: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageElement {
    /// Id of an entry of `Design::images`.
    pub image: Uuid,
    pub fit: Fit,
    pub radius: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShapeElement {
    pub fill: String,
    pub radius: f64,
    pub border_color: String,
    pub border_width: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ElementKind {
    Text(TextElement),
    Image(ImageElement),
    Shape(ShapeElement),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Element {
    pub id: Uuid,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rotation: f64,
    pub opacity: f64,
    pub visible: bool,
    pub show_if: Option<String>,
    pub kind: ElementKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImageSource {
    /// A graphic bundled with the client. Only the key is stored (allowlist).
    Builtin { key: String },
    /// An uploaded image of the project, identified by `ImageEntry::id`.
    Upload {},
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageEntry {
    pub id: Uuid,
    pub name: String,
    pub source: ImageSource,
}

#[derive(Debug, Clone)]
pub struct Design {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub ratio: f64,
    pub background_color: String,
    pub background_image: Option<Uuid>,
    pub elements: Vec<Element>,
    pub images: Vec<ImageEntry>,
}

impl Design {
    /// Ids of all images that are uploaded resources of the project.
    pub fn upload_ids(&self) -> Vec<Uuid> {
        self.images
            .iter()
            .filter(|i| matches!(i.source, ImageSource::Upload {}))
            .map(|i| i.id)
            .collect()
    }
}

/// A design together with the revision that `If-Match` refers to.
#[derive(Debug, Clone)]
pub struct StoredDesign {
    pub design: Design,
    pub revision: i64,
}

/// Summary of a design for the list (no document).
#[derive(Debug, Clone)]
pub struct DesignMeta {
    pub id: Uuid,
    pub name: String,
    pub ratio: f64,
    pub revision: i64,
    pub updated_at: DateTime<Utc>,
    pub approx_bytes: i32,
    pub is_active: bool,
}

/// Stored metadata of an uploaded (re-encoded) image.
#[derive(Debug, Clone)]
pub struct DesignImageMeta {
    pub id: Uuid,
    pub content_type: String,
    pub width: i32,
    pub height: i32,
    pub bytes: i32,
    pub sha256: String,
}

/// The bytes of an uploaded image as stored (already re-encoded).
#[derive(Debug, Clone)]
pub struct DesignImageData {
    pub content_type: String,
    pub data: Vec<u8>,
    pub sha256: String,
}
