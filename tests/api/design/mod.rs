//! Integration tests for schedule designs and design images.
//!
//! Like the rest of the suite these talk HTTP to a running server. Every test
//! creates its own project, so tests do not interfere with each other (the
//! per-project rate limits are per project).

use std::io::Cursor;

use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb, Rgba};
use reqwest::{
    Method, StatusCode,
    blocking::{RequestBuilder, Response},
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::get_client;

mod cascade_test;
mod design_test;
mod image_test;
mod participant_test;

// ---------------------------------------------------------------------------
// Request helpers
// ---------------------------------------------------------------------------

pub fn request(method: Method, path: &str, token: Option<&str>) -> RequestBuilder {
    let (client, base_url) = get_client();
    let mut req = client
        .request(method, format!("{base_url}{path}"))
        .header("x-forwarded-for", "127.0.0.1");
    if let Some(t) = token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    req
}

pub fn designs_path(project: &Uuid) -> String {
    format!("/project/{project}/designs")
}

pub fn design_path(project: &Uuid, design: &Uuid) -> String {
    format!("/project/{project}/design/{design}")
}

pub fn active_design_path(project: &Uuid) -> String {
    format!("/project/{project}/active_design")
}

pub fn image_path(project: &Uuid, image: &Uuid) -> String {
    format!("/project/{project}/design_image/{image}")
}

pub fn list_designs(project: &Uuid, token: &str) -> Response {
    request(Method::GET, &designs_path(project), Some(token))
        .send()
        .unwrap()
}

/// `POST /project/{id}/design/{design_id}`: the client chooses the id.
pub fn create_design(project: &Uuid, design: &Uuid, token: &str, body: &Value) -> Response {
    create_design_raw(
        project,
        design,
        token,
        body.to_string().into_bytes(),
        "application/json",
    )
}

pub fn create_design_raw(
    project: &Uuid,
    design: &Uuid,
    token: &str,
    body: Vec<u8>,
    content_type: &str,
) -> Response {
    request(Method::POST, &design_path(project, design), Some(token))
        .header("content-type", content_type)
        .body(body)
        .send()
        .unwrap()
}

/// Creates a design with a fresh id and returns that id.
pub fn create_design_ok(project: &Uuid, token: &str, body: &Value) -> Uuid {
    let id = Uuid::new_v4();
    let res = create_design(project, &id, token, body);
    assert_eq!(res.status(), StatusCode::OK, "{:?}", res.text());
    id
}

pub fn get_design(project: &Uuid, design: &Uuid, token: &str) -> Response {
    request(Method::GET, &design_path(project, design), Some(token))
        .send()
        .unwrap()
}

/// `PATCH /project/{id}/design/{design_id}` with `If-Match`.
pub fn patch_design(
    project: &Uuid,
    design: &Uuid,
    token: &str,
    if_match: Option<&str>,
    body: &Value,
) -> Response {
    let mut req = request(Method::PATCH, &design_path(project, design), Some(token))
        .header("content-type", "application/json")
        .body(body.to_string());
    if let Some(m) = if_match {
        req = req.header("if-match", m);
    }
    req.send().unwrap()
}

pub fn delete_design(project: &Uuid, design: &Uuid, token: &str) -> Response {
    request(Method::DELETE, &design_path(project, design), Some(token))
        .send()
        .unwrap()
}

pub fn set_active(project: &Uuid, token: &str, body: &Value) -> Response {
    request(Method::PATCH, &active_design_path(project), Some(token))
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .unwrap()
}

pub fn activate(project: &Uuid, design: &Uuid, token: &str) {
    let res = set_active(project, token, &json!({ "design_id": design }));
    assert_eq!(res.status(), StatusCode::OK);
}

/// `POST /project/{id}/design_image/{image_id}` with the raw image as body.
pub fn upload(project: &Uuid, image: &Uuid, token: &str, bytes: Vec<u8>) -> Response {
    upload_with_type(project, image, token, bytes, "application/octet-stream")
}

/// One upload attempt, no retry.
pub fn upload_once(
    project: &Uuid,
    image: &Uuid,
    token: &str,
    bytes: Vec<u8>,
    content_type: &str,
) -> Response {
    request(Method::POST, &image_path(project, image), Some(token))
        .header("content-type", content_type)
        .body(bytes)
        .send()
        .unwrap()
}

/// Like the real client: a `429` (the pod is busy decoding other images) is
/// retried after the announced `Retry-After`. Use [`upload_once`] to see a 429.
pub fn upload_with_type(
    project: &Uuid,
    image: &Uuid,
    token: &str,
    bytes: Vec<u8>,
    content_type: &str,
) -> Response {
    let mut response = upload_once(project, image, token, bytes.clone(), content_type);
    for _ in 0..10 {
        if response.status() != StatusCode::TOO_MANY_REQUESTS {
            break;
        }
        let wait = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1);
        std::thread::sleep(std::time::Duration::from_secs(wait.min(5)));
        response = upload_once(project, image, token, bytes.clone(), content_type);
    }
    response
}

pub fn upload_ok(project: &Uuid, image: &Uuid, token: &str, bytes: Vec<u8>) -> Value {
    let res = upload(project, image, token, bytes);
    assert_eq!(res.status(), StatusCode::OK);
    res.json().unwrap()
}

pub fn get_image(project: &Uuid, image: &Uuid, token: &str) -> Response {
    request(Method::GET, &image_path(project, image), Some(token))
        .send()
        .unwrap()
}

pub fn delete_image(project: &Uuid, image: &Uuid, token: &str) -> Response {
    request(Method::DELETE, &image_path(project, image), Some(token))
        .send()
        .unwrap()
}

pub fn team_design(project: &Uuid, team: &Uuid, access_token: Option<&str>) -> Response {
    let mut req = request(
        Method::GET,
        &format!("/project/{project}/team/{team}/design"),
        None,
    );
    if let Some(t) = access_token {
        req = req.header("x-access-token", t);
    }
    req.send().unwrap()
}

pub fn team_image(
    project: &Uuid,
    team: &Uuid,
    image: &Uuid,
    access_token: Option<&str>,
) -> Response {
    let mut req = request(
        Method::GET,
        &format!("/project/{project}/team/{team}/design/images/{image}"),
        None,
    );
    if let Some(t) = access_token {
        req = req.header("x-access-token", t);
    }
    req.send().unwrap()
}

pub fn error_of(res: Response) -> String {
    let json: Value = res.json().expect("error body must be JSON");
    json["error"].as_str().expect("`error` field").to_string()
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

pub const BUILTIN_ID: &str = "9c4ed6e6-f83d-4cc9-b543-32277afd23e8";

/// A valid design (floats everywhere so that a round trip compares equal).
pub fn sample_design() -> Value {
    json!({
        "version": 1,
        "name": "Classic timeline",
        "ratio": 1.25,
        "background_color": "#F8EFE1",
        "background_image": null,
        "elements": [
            {
                "id": Uuid::new_v4().to_string(),
                "name": "Pot", "x": 1.0, "y": 0.4, "w": 25.0, "h": 20.0,
                "rotation": 0.0, "opacity": 1.0, "visible": true, "show_if": null,
                "kind": { "type": "image", "image": BUILTIN_ID, "fit": "contain", "radius": 0.0 }
            },
            {
                "id": Uuid::new_v4().to_string(),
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
                "id": Uuid::new_v4().to_string(),
                "name": "Box", "x": 5.0, "y": 30.0, "w": 90.0, "h": 10.0,
                "rotation": 0.0, "opacity": 1.0, "visible": true, "show_if": "team_diets",
                "kind": { "type": "shape", "fill": "#FFFFFF", "radius": 2.0,
                          "border_color": "#000000", "border_width": 0.0 }
            }
        ],
        "images": [
            { "id": BUILTIN_ID, "name": "Pot", "source": { "type": "builtin", "key": "pot" } }
        ]
    })
}

/// [`sample_design`] plus an uploaded image that is used as an element.
pub fn design_with_upload(image_id: &Uuid) -> Value {
    let mut design = sample_design();
    design["images"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": image_id, "name": "logo.png", "source": { "type": "upload" } }));
    design["elements"].as_array_mut().unwrap().push(json!({
        "id": Uuid::new_v4().to_string(),
        "name": "Logo", "x": 1.0, "y": 1.0, "w": 10.0, "h": 10.0,
        "rotation": 0.0, "opacity": 1.0, "visible": true, "show_if": null,
        "kind": { "type": "image", "image": image_id, "fit": "cover", "radius": 0.0 }
    }));
    design
}

pub fn png(width: u32, height: u32) -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, _> = ImageBuffer::from_fn(width, height, |x, y| {
        Rgb([(x % 251) as u8, (y % 241) as u8, 40])
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

/// A PNG that does not compress (about 3 bytes per pixel).
pub fn noise_png(width: u32, height: u32, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let img: ImageBuffer<Rgb<u8>, _> = ImageBuffer::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        Rgb([state as u8, (state >> 8) as u8, (state >> 16) as u8])
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

pub fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, _> = ImageBuffer::from_fn(width, height, |x, y| {
        Rgb([(x % 251) as u8, (y % 241) as u8, 40])
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Jpeg)
        .unwrap();
    out
}

/// A JPEG with an EXIF segment that carries a GPS marker and an orientation.
pub fn jpeg_with_exif(base: &[u8], orientation: u16) -> Vec<u8> {
    let mut tiff: Vec<u8> = Vec::new();
    tiff.extend_from_slice(b"MM\x00\x2a\x00\x00\x00\x08");
    tiff.extend_from_slice(&[0x00, 0x01]);
    tiff.extend_from_slice(&[0x01, 0x12, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01]);
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    tiff.extend_from_slice(b"GPSLatitude=52.5200N SECRET-MARKER");
    let mut segment = b"Exif\0\0".to_vec();
    segment.extend_from_slice(&tiff);
    let len = (segment.len() + 2) as u16;
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&segment);
    out.extend_from_slice(&base[2..]);
    out
}

pub fn animated_gif() -> Vec<u8> {
    use image::{Frame, codecs::gif::GifEncoder};
    let mut out = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut out);
        let frames =
            (0..2).map(|i| Frame::new(ImageBuffer::from_pixel(8, 8, Rgba([i * 100, 0, 0, 255]))));
        encoder.encode_frames(frames).unwrap();
    }
    out
}

pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}
