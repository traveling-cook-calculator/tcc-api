use std::collections::HashSet;

use axum::{
    Extension,
    extract::{Path, State},
    http::{HeaderValue, header::ETAG},
    response::IntoResponse,
};
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;
use validator::{Validate, ValidationError, ValidationErrors};

use super::{
    response::{IfMatch, etag_for_revision},
    validate::{self, BUILTIN_KEYS, MAX_ELEMENTS, MAX_IMAGE_ENTRIES, rule},
};
use crate::{
    AppState,
    api::{
        auth::Claims,
        validated_json::{StrictValidatedJson, ValidatedJson},
    },
    application::design,
    domain::design::{
        Align, Design, DesignImageMeta, Element, ElementKind, Fit, Font, IconTint, ImageElement,
        ImageEntry, ImageSource, MAX_UPLOADS_PER_PROJECT, Missing, ShapeElement, TextElement,
        VAlign,
    },
    error::AppError,
};

// ---------------------------------------------------------------------------
// Enums (same values on the wire as in the domain)
// ---------------------------------------------------------------------------

macro_rules! dto_enum {
    ($dto:ident, $domain:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $dto {
            $($variant),+
        }

        impl $dto {
            pub fn to_domain(self) -> $domain {
                match self {
                    $($dto::$variant => $domain::$variant),+
                }
            }

            pub fn from_domain(value: $domain) -> Self {
                match value {
                    $($domain::$variant => $dto::$variant),+
                }
            }
        }
    };
}

dto_enum!(
    FontDTO,
    Font {
        Inter,
        ArchivoBlack,
        Bebas,
        Playfair,
        Pacifico,
        Chewy,
        Gluten
    }
);
dto_enum!(
    AlignDTO,
    Align {
        Left,
        Center,
        Right
    }
);
dto_enum!(
    VAlignDTO,
    VAlign {
        Top,
        Middle,
        Bottom
    }
);
dto_enum!(FitDTO, Fit { Cover, Contain });
dto_enum!(
    IconTintDTO,
    IconTint {
        Orange,
        Dark,
        Light
    }
);

/// `"hide"`, `"empty"` or `{"text": "<up to 40 characters>"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingDTO {
    Hide,
    Empty,
    Text(String),
}

impl MissingDTO {
    fn to_domain(&self) -> Missing {
        match self {
            MissingDTO::Hide => Missing::Hide,
            MissingDTO::Empty => Missing::Empty,
            MissingDTO::Text(t) => Missing::Text(t.clone()),
        }
    }

    fn from_domain(value: Missing) -> Self {
        match value {
            Missing::Hide => MissingDTO::Hide,
            Missing::Empty => MissingDTO::Empty,
            Missing::Text(t) => MissingDTO::Text(t),
        }
    }
}

fn validate_missing(value: &MissingDTO) -> Result<(), ValidationError> {
    match value {
        MissingDTO::Text(t) => validate::validate_missing_text(t),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------------------
// Elements
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct TextElementDTO {
    #[validate(custom(function = "validate::validate_text_body"))]
    pub text: String,
    pub font: FontDTO,
    #[validate(custom(function = "validate::validate_font_size"))]
    pub size: f64,
    #[validate(custom(function = "validate::validate_color"))]
    pub color: String,
    pub bold: bool,
    pub italic: bool,
    pub uppercase: bool,
    pub align: AlignDTO,
    pub valign: VAlignDTO,
    #[validate(custom(function = "validate::validate_line_height"))]
    pub line_height: f64,
    #[validate(custom(function = "validate::validate_letter_spacing"))]
    pub letter_spacing: f64,
    #[validate(custom(function = "validate_missing"))]
    pub missing: MissingDTO,
    pub icon_tint: IconTintDTO,
    pub shrink: bool,
    #[validate(custom(function = "validate::validate_block_gap"))]
    pub block_gap: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ImageElementDTO {
    /// Id of an entry of `images` (checked together with the whole design).
    pub image: Uuid,
    pub fit: FitDTO,
    #[validate(custom(function = "validate::validate_radius"))]
    pub radius: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ShapeElementDTO {
    #[validate(custom(function = "validate::validate_color"))]
    pub fill: String,
    #[validate(custom(function = "validate::validate_radius"))]
    pub radius: f64,
    #[validate(custom(function = "validate::validate_color"))]
    pub border_color: String,
    #[validate(custom(function = "validate::validate_border_width"))]
    pub border_width: f64,
}

/// Only `text`, `image` and `shape` are accepted when writing. The legacy
/// `list` type is converted by the client when it loads old files.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ElementKindDTO {
    Text(TextElementDTO),
    Image(ImageElementDTO),
    Shape(ShapeElementDTO),
}

impl Validate for ElementKindDTO {
    fn validate(&self) -> Result<(), ValidationErrors> {
        match self {
            ElementKindDTO::Text(t) => t.validate(),
            ElementKindDTO::Image(i) => i.validate(),
            ElementKindDTO::Shape(s) => s.validate(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ElementDTO {
    pub id: Uuid,
    #[validate(custom(function = "validate::validate_short_name"))]
    pub name: String,
    #[validate(custom(function = "validate::validate_position"))]
    pub x: f64,
    #[validate(custom(function = "validate::validate_position"))]
    pub y: f64,
    #[validate(custom(function = "validate::validate_extent"))]
    pub w: f64,
    #[validate(custom(function = "validate::validate_extent"))]
    pub h: f64,
    #[validate(custom(function = "validate::validate_rotation"))]
    pub rotation: f64,
    #[validate(custom(function = "validate::validate_opacity"))]
    pub opacity: f64,
    pub visible: bool,
    #[serde(default)]
    #[validate(custom(function = "validate::validate_show_if"))]
    pub show_if: Option<String>,
    #[validate(nested)]
    pub kind: ElementKindDTO,
}

impl ElementDTO {
    fn to_domain(&self) -> Element {
        let kind = match &self.kind {
            ElementKindDTO::Text(t) => ElementKind::Text(TextElement {
                text: t.text.clone(),
                font: t.font.to_domain(),
                size: t.size,
                color: t.color.clone(),
                bold: t.bold,
                italic: t.italic,
                uppercase: t.uppercase,
                align: t.align.to_domain(),
                valign: t.valign.to_domain(),
                line_height: t.line_height,
                letter_spacing: t.letter_spacing,
                missing: t.missing.to_domain(),
                icon_tint: t.icon_tint.to_domain(),
                shrink: t.shrink,
                block_gap: t.block_gap,
            }),
            ElementKindDTO::Image(i) => ElementKind::Image(ImageElement {
                image: i.image,
                fit: i.fit.to_domain(),
                radius: i.radius,
            }),
            ElementKindDTO::Shape(s) => ElementKind::Shape(ShapeElement {
                fill: s.fill.clone(),
                radius: s.radius,
                border_color: s.border_color.clone(),
                border_width: s.border_width,
            }),
        };
        Element {
            id: self.id,
            name: self.name.clone(),
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
            rotation: self.rotation,
            opacity: self.opacity,
            visible: self.visible,
            show_if: self.show_if.clone(),
            kind,
        }
    }

    fn from_domain(element: Element) -> Self {
        let kind = match element.kind {
            ElementKind::Text(t) => ElementKindDTO::Text(TextElementDTO {
                text: t.text,
                font: FontDTO::from_domain(t.font),
                size: t.size,
                color: t.color,
                bold: t.bold,
                italic: t.italic,
                uppercase: t.uppercase,
                align: AlignDTO::from_domain(t.align),
                valign: VAlignDTO::from_domain(t.valign),
                line_height: t.line_height,
                letter_spacing: t.letter_spacing,
                missing: MissingDTO::from_domain(t.missing),
                icon_tint: IconTintDTO::from_domain(t.icon_tint),
                shrink: t.shrink,
                block_gap: t.block_gap,
            }),
            ElementKind::Image(i) => ElementKindDTO::Image(ImageElementDTO {
                image: i.image,
                fit: FitDTO::from_domain(i.fit),
                radius: i.radius,
            }),
            ElementKind::Shape(s) => ElementKindDTO::Shape(ShapeElementDTO {
                fill: s.fill,
                radius: s.radius,
                border_color: s.border_color,
                border_width: s.border_width,
            }),
        };
        ElementDTO {
            id: element.id,
            name: element.name,
            x: element.x,
            y: element.y,
            w: element.w,
            h: element.h,
            rotation: element.rotation,
            opacity: element.opacity,
            visible: element.visible,
            show_if: element.show_if,
            kind,
        }
    }
}

// ---------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ImageSourceDTO {
    Builtin { key: String },
    Upload {},
}

fn validate_image_source(source: &ImageSourceDTO) -> Result<(), ValidationError> {
    match source {
        ImageSourceDTO::Builtin { key } if !BUILTIN_KEYS.contains(&key.as_str()) => {
            Err(rule("builtin_key", "is not a known graphic"))
        }
        _ => Ok(()),
    }
}

/// An entry of `images`. For uploads the `id` is an image of the project. The
/// metadata fields are read-only: the server adds them in responses and ignores
/// them when a client sends them back.
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ImageEntryDTO {
    pub id: Uuid,
    #[validate(custom(function = "validate::validate_short_name"))]
    pub name: String,
    #[validate(custom(function = "validate_image_source"))]
    pub source: ImageSourceDTO,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl ImageEntryDTO {
    fn to_domain(&self) -> ImageEntry {
        ImageEntry {
            id: self.id,
            name: self.name.clone(),
            source: match &self.source {
                ImageSourceDTO::Builtin { key } => ImageSource::Builtin { key: key.clone() },
                ImageSourceDTO::Upload {} => ImageSource::Upload {},
            },
        }
    }

    fn from_domain(entry: ImageEntry, metas: &[DesignImageMeta]) -> Self {
        let meta = match entry.source {
            ImageSource::Upload {} => metas.iter().find(|m| m.id == entry.id),
            ImageSource::Builtin { .. } => None,
        };
        ImageEntryDTO {
            id: entry.id,
            name: entry.name,
            source: match entry.source {
                ImageSource::Builtin { key } => ImageSourceDTO::Builtin { key },
                ImageSource::Upload {} => ImageSourceDTO::Upload {},
            },
            content_type: meta.map(|m| m.content_type.clone()),
            width: meta.map(|m| m.width),
            height: meta.map(|m| m.height),
            bytes: meta.map(|m| m.bytes),
            sha256: meta.map(|m| m.sha256.clone()),
        }
    }
}

// ---------------------------------------------------------------------------
// The design
// ---------------------------------------------------------------------------

/// A design as sent by the client and as returned by the server. Coordinates
/// are percentages of the sheet width/height, `ratio` is height / width.
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[validate(schema(function = "validate_design_schema"))]
pub struct DesignDTO {
    #[validate(custom(function = "validate::validate_version"))]
    pub version: u32,
    #[validate(custom(function = "validate::validate_design_name"))]
    pub name: String,
    #[validate(custom(function = "validate::validate_ratio"))]
    pub ratio: f64,
    #[validate(custom(function = "validate::validate_color"))]
    pub background_color: String,
    #[serde(default)]
    pub background_image: Option<Uuid>,
    #[validate(custom(function = "validate_elements_count"), nested)]
    pub elements: Vec<ElementDTO>,
    #[validate(custom(function = "validate_image_entries_count"), nested)]
    pub images: Vec<ImageEntryDTO>,
}

fn validate_elements_count(elements: &[ElementDTO]) -> Result<(), ValidationError> {
    if elements.len() > MAX_ELEMENTS {
        return Err(rule("too_many", format!("at most {MAX_ELEMENTS} elements")));
    }
    Ok(())
}

fn validate_image_entries_count(images: &[ImageEntryDTO]) -> Result<(), ValidationError> {
    if images.len() > MAX_IMAGE_ENTRIES {
        return Err(rule(
            "too_many",
            format!("images: at most {MAX_IMAGE_ENTRIES} entries"),
        ));
    }
    Ok(())
}

/// Rules that involve several parts of the design: unique ids, the number of
/// uploads and that every reference points to an entry of `images`.
fn validate_design_schema(design: &DesignDTO) -> Result<(), ValidationError> {
    let mut image_ids = HashSet::new();
    let mut uploads = 0usize;
    for (i, image) in design.images.iter().enumerate() {
        if !image_ids.insert(image.id) {
            return Err(rule("unique", format!("images[{i}].id: must be unique")));
        }
        if matches!(image.source, ImageSourceDTO::Upload {}) {
            uploads += 1;
        }
    }
    if uploads > MAX_UPLOADS_PER_PROJECT {
        return Err(rule(
            "too_many_uploads",
            format!("images: at most {MAX_UPLOADS_PER_PROJECT} uploaded images"),
        ));
    }
    if let Some(background) = design.background_image
        && !image_ids.contains(&background)
    {
        return Err(rule(
            "reference",
            "background_image: must reference an entry of images",
        ));
    }

    let mut element_ids = HashSet::new();
    for (i, element) in design.elements.iter().enumerate() {
        if !element_ids.insert(element.id) {
            return Err(rule("unique", format!("elements[{i}].id: must be unique")));
        }
        if let ElementKindDTO::Image(image) = &element.kind
            && !image_ids.contains(&image.image)
        {
            return Err(rule(
                "reference",
                format!("elements[{i}].kind.image: must reference an entry of images"),
            ));
        }
    }
    Ok(())
}

impl DesignDTO {
    pub fn to_domain(&self, project_id: &Uuid, design_id: &Uuid) -> Design {
        Design {
            id: *design_id,
            project_id: *project_id,
            name: self.name.clone(),
            ratio: self.ratio,
            background_color: self.background_color.clone(),
            background_image: self.background_image,
            elements: self.elements.iter().map(ElementDTO::to_domain).collect(),
            images: self.images.iter().map(ImageEntryDTO::to_domain).collect(),
        }
    }

    pub fn from_domain(design: Design, metas: &[DesignImageMeta]) -> Self {
        DesignDTO {
            version: 1,
            name: design.name,
            ratio: design.ratio,
            background_color: design.background_color,
            background_image: design.background_image,
            elements: design
                .elements
                .into_iter()
                .map(ElementDTO::from_domain)
                .collect(),
            images: design
                .images
                .into_iter()
                .map(|entry| ImageEntryDTO::from_domain(entry, metas))
                .collect(),
        }
    }
}

/// `{"design_id": <uuid or null>}`. The key is required: a missing key must not
/// silently clear the active design.
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ActiveDesignDTO {
    #[serde(deserialize_with = "present_option")]
    pub design_id: Option<Uuid>,
}

fn present_option<'de, D>(deserializer: D) -> Result<Option<Uuid>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<Uuid>::deserialize(deserializer)
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// Create a design. The id is chosen by the client (like all other resources);
/// an id that is already used in this project -> 409. At most 8 designs per
/// project.
#[tracing::instrument(skip(claims, state, payload))]
pub(super) async fn create_design(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path((project_id, design_id)): Path<(Uuid, Uuid)>,
    StrictValidatedJson(payload): StrictValidatedJson<DesignDTO>,
) -> Result<(), AppError> {
    state.design_limits.check_write(&project_id, &claims.sub)?;
    design::create(
        &mut state.db,
        &claims.sub,
        &payload.to_domain(&project_id, &design_id),
    )
    .await
}

/// Replace a design. `If-Match` (the `ETag` of the last read) is mandatory:
/// 428 without it, 412 if the design was changed in the meantime. The new
/// revision is returned as `ETag`.
#[tracing::instrument(skip(claims, state, payload))]
pub(super) async fn update_design(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path((project_id, design_id)): Path<(Uuid, Uuid)>,
    IfMatch(expected_revision): IfMatch,
    StrictValidatedJson(payload): StrictValidatedJson<DesignDTO>,
) -> Result<impl IntoResponse, AppError> {
    state.design_limits.check_write(&project_id, &claims.sub)?;
    let revision = design::update(
        &mut state.db,
        &claims.sub,
        &payload.to_domain(&project_id, &design_id),
        expected_revision,
    )
    .await?;
    let etag = HeaderValue::from_str(&etag_for_revision(revision))
        .map_err(|e| AppError::internal_error(e.into()))?;
    Ok(([(ETAG, etag)], ()))
}

/// Delete a design (the active design: `active` becomes null).
#[tracing::instrument(skip(claims, state))]
pub(super) async fn delete_design(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path((project_id, design_id)): Path<(Uuid, Uuid)>,
) -> Result<(), AppError> {
    state.design_limits.check_write(&project_id, &claims.sub)?;
    design::delete(&mut state.db, &project_id, &claims.sub, &design_id).await
}

/// Set (or clear with `null`) the active design, the only one that
/// participants can see.
#[tracing::instrument(skip(claims, state, payload))]
pub(super) async fn set_active_design(
    Extension(claims): Extension<Claims>,
    State(mut state): State<AppState>,
    Path(project_id): Path<Uuid>,
    ValidatedJson(payload): ValidatedJson<ActiveDesignDTO>,
) -> Result<(), AppError> {
    state.design_limits.check_write(&project_id, &claims.sub)?;
    design::set_active(&mut state.db, &project_id, &claims.sub, payload.design_id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::validated_json::parse_strict;
    use serde_json::{Value, json};

    const IMG_ID: &str = "9c4ed6e6-f83d-4cc9-b543-32277afd23e8";
    const UPLOAD_ID: &str = "00000000-0000-0000-0000-000000001111";

    fn sample() -> Value {
        json!({
            "version": 1,
            "name": "Classic timeline",
            "ratio": 1.25,
            "background_color": "#F8EFE1",
            "background_image": null,
            "elements": [
                {
                    "id": "d8d07bf2-7253-4739-8799-5ad12249ec24",
                    "name": "Pot", "x": 1.0, "y": 0.4, "w": 25.0, "h": 20.0,
                    "rotation": 0.0, "opacity": 1.0, "visible": true, "show_if": null,
                    "kind": { "type": "image", "image": IMG_ID, "fit": "contain", "radius": 0.0 }
                },
                {
                    "id": "35d72b78-6609-4771-93ea-31e5e76b8de5",
                    "name": "Title", "x": 25.0, "y": 2.4, "w": 50.0, "h": 16.0,
                    "rotation": 0.0, "opacity": 1.0, "visible": true, "show_if": null,
                    "kind": {
                        "type": "text", "text": "Sommerfest 2026\n{team_name}",
                        "font": "chewy", "size": 9.6, "color": "#5B3F2E",
                        "bold": false, "italic": false, "uppercase": false,
                        "align": "center", "valign": "middle",
                        "line_height": 1.25, "letter_spacing": 0.0,
                        "missing": "hide", "icon_tint": "orange", "shrink": false,
                        "block_gap": 0.6
                    }
                },
                {
                    "id": "5f1e0c52-1d35-4a6b-8a47-0c5c3f2d6d10",
                    "name": "Box", "x": 5.0, "y": 30.0, "w": 90.0, "h": 10.0,
                    "rotation": 0.0, "opacity": 1.0, "visible": true, "show_if": "team_diets",
                    "kind": { "type": "shape", "fill": "#FFFFFF", "radius": 2.0,
                              "border_color": "#000000", "border_width": 0.0 }
                }
            ],
            "images": [
                { "id": IMG_ID, "name": "Pot", "source": { "type": "builtin", "key": "pot" } },
                { "id": UPLOAD_ID, "name": "logo.png", "source": { "type": "upload" } }
            ]
        })
    }

    fn parse(v: &Value) -> Result<DesignDTO, AppError> {
        parse_strict::<DesignDTO>(v.to_string().as_bytes())
    }

    fn status(err: AppError) -> u16 {
        axum::response::IntoResponse::into_response(err)
            .status()
            .as_u16()
    }

    fn rejected(v: &Value) -> bool {
        parse(v).is_err()
    }

    #[test]
    fn the_sample_is_valid_and_survives_a_round_trip() {
        let dto = parse(&sample()).expect("valid");
        let domain = dto.to_domain(&Uuid::new_v4(), &Uuid::new_v4());
        assert_eq!(domain.upload_ids().len(), 1);
        // the domain is what is stored as JSONB: it must round trip as well
        let back = DesignDTO::from_domain(domain, &[]);
        assert_eq!(
            serde_json::to_value(&back).unwrap(),
            sample_without_readonly()
        );
    }

    fn sample_without_readonly() -> Value {
        sample()
    }

    #[test]
    fn errors_are_422_for_rules_and_400_for_broken_json() {
        let mut v = sample();
        v["version"] = json!(2);
        assert_eq!(status(parse(&v).unwrap_err()), 422);
        assert_eq!(status(parse_strict::<DesignDTO>(b"{").unwrap_err()), 400);
        assert_eq!(status(parse_strict::<DesignDTO>(b"[1]").unwrap_err()), 422);
        assert_eq!(
            status(parse_strict::<DesignDTO>(b"\xff\xfe").unwrap_err()),
            400
        );
    }

    #[test]
    fn unknown_fields_are_rejected_everywhere() {
        for ptr in [
            "",
            "/elements/0",
            "/elements/0/kind",
            "/images/1",
            "/images/1/source",
        ] {
            let mut v = sample();
            let target = if ptr.is_empty() {
                &mut v
            } else {
                v.pointer_mut(ptr).unwrap()
            };
            target["extra"] = json!(1);
            assert!(rejected(&v), "{ptr}");
        }
        let mut v = sample();
        v["elements"][1]["kind"]["missing"] = json!({"text": "x", "extra": 1});
        assert!(rejected(&v));
    }

    #[test]
    fn read_only_image_fields_are_accepted_and_ignored() {
        let mut v = sample();
        v["images"][1]["content_type"] = json!("image/png");
        v["images"][1]["width"] = json!(10);
        v["images"][1]["height"] = json!(10);
        v["images"][1]["bytes"] = json!(100);
        v["images"][1]["sha256"] = json!("abc");
        let dto = parse(&v).unwrap();
        let domain = dto.to_domain(&Uuid::new_v4(), &Uuid::new_v4());
        let stored = serde_json::to_value(&domain.images).unwrap();
        assert!(stored[1].get("sha256").is_none() && stored[1].get("width").is_none());
    }

    #[test]
    fn only_text_image_and_shape_are_element_types() {
        let mut v = sample();
        v["elements"][2]["kind"] = json!({"type": "list", "items": []});
        assert!(rejected(&v));
    }

    #[test]
    fn duplicate_keys_and_deep_nesting_are_rejected() {
        let raw = sample().to_string();
        for body in [
            raw.replacen("\"version\":1", "\"version\":1,\"version\":1", 1),
            raw.replacen(
                "\"fit\":\"contain\"",
                "\"fit\":\"contain\",\"fit\":\"cover\"",
                1,
            ),
        ] {
            assert_eq!(
                status(parse_strict::<DesignDTO>(body.as_bytes()).unwrap_err()),
                422
            );
        }
        let mut v = sample();
        let mut nested = json!(1);
        for _ in 0..60 {
            nested = json!([nested]);
        }
        v["extra"] = nested;
        assert!(rejected(&v));
    }

    #[test]
    fn non_finite_numbers_are_rejected() {
        for literal in ["1e999", "-1e999", "NaN", "Infinity", "-Infinity"] {
            let body =
                sample()
                    .to_string()
                    .replacen("\"ratio\":1.25", &format!("\"ratio\":{literal}"), 1);
            assert!(
                parse_strict::<DesignDTO>(body.as_bytes()).is_err(),
                "{literal}"
            );
        }
    }

    #[test]
    fn every_range_is_exact() {
        let cases: Vec<(&str, Vec<f64>, Vec<f64>)> = vec![
            ("/ratio", vec![0.3, 3.0], vec![0.29, 3.01]),
            ("/elements/0/x", vec![-100.0, 200.0], vec![-100.01, 200.01]),
            ("/elements/0/y", vec![-100.0, 200.0], vec![-100.01, 200.01]),
            ("/elements/0/w", vec![0.1, 300.0], vec![0.09, 300.01, 0.0]),
            ("/elements/0/h", vec![0.1, 300.0], vec![0.09, 300.01, 0.0]),
            (
                "/elements/0/rotation",
                vec![-360.0, 360.0],
                vec![-360.1, 360.1],
            ),
            ("/elements/0/opacity", vec![0.0, 1.0], vec![-0.01, 1.01]),
            ("/elements/0/kind/radius", vec![0.0, 50.0], vec![-0.1, 50.1]),
            ("/elements/1/kind/size", vec![0.5, 60.0], vec![0.49, 60.01]),
            (
                "/elements/1/kind/line_height",
                vec![0.7, 3.0],
                vec![0.69, 3.01],
            ),
            (
                "/elements/1/kind/letter_spacing",
                vec![-10.0, 50.0],
                vec![-10.1, 50.1],
            ),
            (
                "/elements/1/kind/block_gap",
                vec![0.0, 5.0],
                vec![-0.1, 5.1],
            ),
            ("/elements/2/kind/radius", vec![0.0, 50.0], vec![-0.1, 50.1]),
            (
                "/elements/2/kind/border_width",
                vec![0.0, 20.0],
                vec![-0.1, 20.1],
            ),
        ];
        for (ptr, ok, bad) in cases {
            for value in ok {
                let mut v = sample();
                *v.pointer_mut(ptr).unwrap() = json!(value);
                parse(&v).unwrap_or_else(|_| panic!("{ptr}={value} must be ok"));
            }
            for value in bad {
                let mut v = sample();
                *v.pointer_mut(ptr).unwrap() = json!(value);
                assert!(rejected(&v), "{ptr}={value} must be rejected");
            }
        }
    }

    #[test]
    fn counts_are_limited() {
        let element = sample()["elements"][2].clone();
        let make = |n: usize| {
            let mut v = sample();
            v["elements"] = json!(
                (0..n)
                    .map(|_| {
                        let mut e = element.clone();
                        e["id"] = json!(Uuid::new_v4().to_string());
                        e
                    })
                    .collect::<Vec<_>>()
            );
            v
        };
        assert!(parse(&make(60)).is_ok());
        assert!(rejected(&make(61)));

        let uploads = |n: usize| {
            let mut v = sample();
            v["elements"] = json!([]);
            v["images"] = json!(
                (0..n)
                    .map(|_| json!({"id": Uuid::new_v4().to_string(), "name": "u", "source": {"type": "upload"}}))
                    .collect::<Vec<_>>()
            );
            v
        };
        assert!(parse(&uploads(12)).is_ok());
        assert!(rejected(&uploads(13)));

        let builtins = |n: usize| {
            let mut v = sample();
            v["elements"] = json!([]);
            v["images"] = json!(
                (0..n)
                    .map(|i| json!({"id": Uuid::new_v4().to_string(), "name": "b",
                        "source": {"type": "builtin", "key": BUILTIN_KEYS[i % BUILTIN_KEYS.len()]}}))
                    .collect::<Vec<_>>()
            );
            v
        };
        assert!(parse(&builtins(60)).is_ok());
        assert!(rejected(&builtins(61)));
    }

    #[test]
    fn names_and_text_have_exact_limits() {
        for (ptr, max, newline_ok) in [
            ("/name", 60usize, false),
            ("/elements/0/name", 60, false),
            ("/images/1/name", 60, false),
            ("/elements/1/kind/text", 2000, true),
        ] {
            let mut v = sample();
            *v.pointer_mut(ptr).unwrap() = json!("ä".repeat(max));
            assert!(parse(&v).is_ok(), "{ptr} at limit");
            *v.pointer_mut(ptr).unwrap() = json!("ä".repeat(max + 1));
            assert!(rejected(&v), "{ptr} over limit");
            *v.pointer_mut(ptr).unwrap() = json!("a\nb");
            assert_eq!(parse(&v).is_ok(), newline_ok, "{ptr} newline");
        }
        let mut v = sample();
        v["name"] = json!("");
        assert!(rejected(&v));
    }

    #[test]
    fn hostile_text_is_kept_verbatim_or_rejected() {
        let text = "<script>alert(1)</script> **fett** {#guests}{icon:phone}{/guests} \"q\" & ä😀";
        let mut v = sample();
        v["elements"][1]["kind"]["text"] = json!(text);
        let dto = parse(&v).unwrap();
        let domain = dto.to_domain(&Uuid::new_v4(), &Uuid::new_v4());
        let ElementKind::Text(t) = &domain.elements[1].kind else {
            panic!()
        };
        assert_eq!(t.text, text);

        for bad in [
            "a\u{0}b",
            "a\u{202E}b",
            "a\u{2066}b",
            "a\u{7}b",
            "a\tb",
            "a\rb",
        ] {
            for ptr in [
                "/elements/1/kind/text",
                "/name",
                "/elements/0/name",
                "/images/0/name",
            ] {
                let mut v = sample();
                *v.pointer_mut(ptr).unwrap() = json!(bad);
                assert!(rejected(&v), "{ptr} {bad:?}");
            }
        }
        let body = sample().to_string().replacen("Title", "Ti\\u0000tle", 1);
        assert!(parse_strict::<DesignDTO>(body.as_bytes()).is_err());
    }

    #[test]
    fn references_ids_and_allowlist() {
        let mut v = sample();
        v["background_image"] = json!(Uuid::new_v4());
        assert!(rejected(&v));
        let mut v = sample();
        v["background_image"] = json!(UPLOAD_ID);
        assert!(parse(&v).is_ok());
        let mut v = sample();
        v["elements"][0]["kind"]["image"] = json!(Uuid::new_v4());
        assert!(rejected(&v));
        let mut v = sample();
        v["elements"][1]["id"] = v["elements"][0]["id"].clone();
        assert!(rejected(&v));
        let mut v = sample();
        v["images"][1]["id"] = v["images"][0]["id"].clone();
        assert!(rejected(&v));
        let mut v = sample();
        v["elements"][0]["id"] = json!("not-a-uuid");
        assert!(rejected(&v));
        for bad in ["../etc/passwd", "POT", "pot ", "", "unknown"] {
            let mut v = sample();
            v["images"][0]["source"]["key"] = json!(bad);
            assert!(rejected(&v), "{bad:?}");
        }
        for key in BUILTIN_KEYS {
            let mut v = sample();
            v["images"][0]["source"]["key"] = json!(key);
            assert!(parse(&v).is_ok(), "{key}");
        }
    }

    #[test]
    fn colors_are_checked_everywhere() {
        for ptr in [
            "/background_color",
            "/elements/1/kind/color",
            "/elements/2/kind/fill",
            "/elements/2/kind/border_color",
        ] {
            for bad in [
                "url(javascript:alert(1))",
                "red",
                "#fff;x:y",
                "#fff}",
                "var(--x)",
            ] {
                let mut v = sample();
                *v.pointer_mut(ptr).unwrap() = json!(bad);
                assert!(rejected(&v), "{ptr} {bad}");
            }
        }
    }

    #[test]
    fn show_if_and_missing() {
        for ok in ["a", "team_diets", &"a".repeat(40)] {
            let mut v = sample();
            v["elements"][2]["show_if"] = json!(ok);
            assert!(parse(&v).is_ok(), "{ok}");
        }
        for bad in ["", "A", "a-b", "{a}", &"a".repeat(41)] {
            let mut v = sample();
            v["elements"][2]["show_if"] = json!(bad);
            assert!(rejected(&v), "{bad:?}");
        }
        for ok in [
            json!("hide"),
            json!("empty"),
            json!({"text": "n/a"}),
            json!({"text": "ä".repeat(40)}),
        ] {
            let mut v = sample();
            v["elements"][1]["kind"]["missing"] = ok;
            assert!(parse(&v).is_ok());
        }
        for bad in [
            json!("show"),
            json!({"text": "ä".repeat(41)}),
            json!({"text": "a\nb"}),
            json!(1),
        ] {
            let mut v = sample();
            v["elements"][1]["kind"]["missing"] = bad.clone();
            assert!(rejected(&v), "{bad}");
        }
    }

    #[test]
    fn enums_are_closed() {
        for (ptr, bad) in [
            ("/elements/1/kind/font", "comic_sans"),
            ("/elements/1/kind/align", "justify"),
            ("/elements/1/kind/valign", "baseline"),
            ("/elements/0/kind/fit", "fill"),
            ("/elements/1/kind/icon_tint", "red"),
        ] {
            let mut v = sample();
            *v.pointer_mut(ptr).unwrap() = json!(bad);
            assert!(rejected(&v), "{ptr}");
        }
    }

    #[test]
    fn error_messages_name_the_field_and_never_the_value() {
        let mut v = sample();
        v["background_color"] = json!("<img src=x onerror=alert(1)>");
        let msg = parse(&v).unwrap_err().to_string();
        assert!(
            msg.contains("background_color") && !msg.contains("onerror"),
            "{msg}"
        );

        let mut v = sample();
        v["elements"][2]["kind"]["radius"] = json!(99.0);
        let msg = parse(&v).unwrap_err().to_string();
        assert!(msg.contains("elements[2].kind.radius"), "{msg}");

        let mut v = sample();
        v["unknown_<b>key"] = json!(1);
        let msg = parse(&v).unwrap_err().to_string();
        assert!(!msg.contains("<b>"), "{msg}");
    }

    #[test]
    fn the_active_design_key_is_required() {
        assert!(serde_json::from_str::<ActiveDesignDTO>("{}").is_err());
        assert!(serde_json::from_str::<ActiveDesignDTO>(r#"{"design_id": null}"#).is_ok());
        assert!(serde_json::from_str::<ActiveDesignDTO>(r#"{"design_id": null, "x": 1}"#).is_err());
        assert!(serde_json::from_str::<ActiveDesignDTO>(r#"{"design_id": 5}"#).is_err());
    }
}
