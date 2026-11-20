use reqwest::{StatusCode, blocking::Response};
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;
use crate::{auth::get_user_1, auth::get_user_2, create_project};

fn project_and_token() -> (Uuid, String) {
    let (token, _) = get_user_1();
    (create_project(), token)
}

fn header<'a>(res: &'a Response, name: &str) -> &'a str {
    res.headers()
        .get(name)
        .unwrap_or_else(|| panic!("missing header {name}"))
        .to_str()
        .unwrap()
}

// ---------------------------------------------------------------------------
// Upload, download, idempotency
// ---------------------------------------------------------------------------

#[test]
fn test_upload_and_download() {
    let (project, token) = project_and_token();
    let id = Uuid::new_v4();
    let source = png(40, 30);

    let res = upload(&project, &id, &token, source.clone());
    assert_eq!(res.status(), StatusCode::OK);
    let meta: Value = res.json().unwrap();
    assert_eq!(meta["id"], json!(id));
    assert_eq!(meta["content_type"], "image/png");
    assert_eq!(meta["width"], 40);
    assert_eq!(meta["height"], 30);
    assert!(meta["bytes"].as_i64().unwrap() > 0);
    assert_eq!(meta["sha256"].as_str().unwrap().len(), 64);

    let res = get_image(&project, &id, &token);
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(header(&res, "content-type"), "image/png");
    assert_eq!(header(&res, "x-content-type-options"), "nosniff");
    assert_eq!(
        header(&res, "content-security-policy"),
        "default-src 'none'; sandbox"
    );
    assert_eq!(header(&res, "content-disposition"), "inline");
    assert_eq!(
        header(&res, "cache-control"),
        "private, max-age=31536000, immutable"
    );
    assert_eq!(header(&res, "cross-origin-resource-policy"), "same-site");
    assert!(!header(&res, "content-disposition").contains("filename"));
    let bytes = res.bytes().unwrap();
    assert_eq!(bytes.len() as i64, meta["bytes"].as_i64().unwrap());
    // the stored file is a real, fresh PNG of the same size
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (40, 30));
}

#[test]
fn test_upload_is_idempotent_and_detects_conflicts() {
    let (project, token) = project_and_token();
    let id = Uuid::new_v4();
    let source = png(20, 20);

    let first: Value = upload_ok(&project, &id, &token, source.clone());
    let res = upload(&project, &id, &token, source.clone());
    assert_eq!(res.status(), StatusCode::OK);
    let second: Value = res.json().unwrap();
    assert_eq!(first, second);

    // same id, different content
    let res = upload(&project, &id, &token, png(21, 21));
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert!(error_of(res).contains("different content"));
    // the original is untouched
    let current: Value = {
        let res = get_image(&project, &id, &token);
        let bytes = res.bytes().unwrap();
        json!(image::load_from_memory(&bytes).unwrap().width())
    };
    assert_eq!(current, 20);
}

#[test]
fn test_same_image_id_in_two_projects_is_independent() {
    let (token, _) = get_user_1();
    let project_a = create_project();
    let project_b = create_project();
    let id = Uuid::new_v4();
    upload_ok(&project_a, &id, &token, png(10, 10));
    // no 409 and no hint that the id exists elsewhere
    upload_ok(&project_b, &id, &token, png(11, 11));
    let a = image::load_from_memory(&get_image(&project_a, &id, &token).bytes().unwrap()).unwrap();
    let b = image::load_from_memory(&get_image(&project_b, &id, &token).bytes().unwrap()).unwrap();
    assert_eq!((a.width(), b.width()), (10, 11));
}

#[test]
fn test_jpeg_stays_jpeg_and_webp_becomes_png() {
    let (project, token) = project_and_token();
    let jpg = Uuid::new_v4();
    let meta = upload_ok(&project, &jpg, &token, jpeg(33, 17));
    assert_eq!(meta["content_type"], "image/jpeg");
    assert_eq!(
        header(&get_image(&project, &jpg, &token), "content-type"),
        "image/jpeg"
    );

    let webp = {
        let img = image::DynamicImage::ImageRgba8(image::ImageBuffer::from_fn(9, 9, |x, y| {
            image::Rgba([x as u8 * 20, y as u8 * 20, 0, 255])
        }));
        let mut out = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut out),
            image::ImageFormat::WebP,
        )
        .unwrap();
        out
    };
    let id = Uuid::new_v4();
    let meta = upload_ok(&project, &id, &token, webp);
    assert_eq!(meta["content_type"], "image/png");
}

// ---------------------------------------------------------------------------
// Privacy and sanitizing
// ---------------------------------------------------------------------------

#[test]
fn test_exif_gps_is_removed_and_orientation_applied() {
    let (project, token) = project_and_token();
    let source = jpeg_with_exif(&jpeg(40, 20), 6);
    assert!(contains(&source, b"SECRET-MARKER"));

    let id = Uuid::new_v4();
    let meta = upload_ok(&project, &id, &token, source);
    // orientation 6 turns the 40x20 picture into 20x40
    assert_eq!(
        (meta["width"].as_i64(), meta["height"].as_i64()),
        (Some(20), Some(40))
    );

    let stored = get_image(&project, &id, &token).bytes().unwrap().to_vec();
    assert!(!contains(&stored, b"SECRET-MARKER"));
    assert!(!contains(&stored, b"GPS"));
    assert!(!contains(&stored, b"Exif"));
}

#[test]
fn test_trailing_data_and_polyglots_are_dropped_or_rejected() {
    let (project, token) = project_and_token();
    let mut with_tail = png(8, 8);
    with_tail.extend_from_slice(b"<script>alert(1)</script>TAIL-MARKER");
    let id = Uuid::new_v4();
    upload_ok(&project, &id, &token, with_tail);
    let stored = get_image(&project, &id, &token).bytes().unwrap().to_vec();
    assert!(!contains(&stored, b"TAIL-MARKER"));

    // script in front of a valid image: not an image at all
    let mut polyglot = b"<script>alert(1)</script>".to_vec();
    polyglot.extend_from_slice(&png(8, 8));
    assert_eq!(
        upload(&project, &Uuid::new_v4(), &token, polyglot).status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
}

// ---------------------------------------------------------------------------
// Rejected inputs
// ---------------------------------------------------------------------------

#[test]
fn test_non_image_types_are_rejected_with_415() {
    let (project, token) = project_and_token();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>".to_vec(),
        ),
        (
            "svg with xml header",
            b"<?xml version=\"1.0\"?><svg/>".to_vec(),
        ),
        ("html", b"<!DOCTYPE html><script>alert(1)</script>".to_vec()),
        ("pdf", b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n".to_vec()),
        ("zip", b"PK\x03\x04\x14\x00\x00\x00\x08\x00".to_vec()),
        ("ico", b"\x00\x00\x01\x00\x01\x00\x10\x10\x00\x00".to_vec()),
        ("tiff", b"II*\x00\x08\x00\x00\x00".to_vec()),
        ("heic", b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00".to_vec()),
        ("plain text", b"hello".to_vec()),
        ("animated gif", animated_gif()),
    ];
    for (name, bytes) in cases {
        let res = upload(&project, &Uuid::new_v4(), &token, bytes);
        assert_eq!(res.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE, "{name}");
        assert!(res.json::<Value>().unwrap()["error"].is_string());
    }
}

#[test]
fn test_client_content_type_and_name_do_not_matter() {
    let (project, token) = project_and_token();
    // SVG announced as PNG is still rejected
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec();
    assert_eq!(
        upload_with_type(&project, &Uuid::new_v4(), &token, svg, "image/png").status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    // a PNG announced as HTML is accepted and delivered as PNG
    let id = Uuid::new_v4();
    let res = upload_with_type(&project, &id, &token, png(8, 8), "text/html");
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        header(&get_image(&project, &id, &token), "content-type"),
        "image/png"
    );
}

#[test]
fn test_broken_images_are_rejected_with_422() {
    let (project, token) = project_and_token();
    let full = png(64, 64);
    for cut in [10, 30, full.len() / 2, full.len() - 8] {
        let res = upload(&project, &Uuid::new_v4(), &token, full[..cut].to_vec());
        assert_eq!(
            res.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "png cut {cut}"
        );
    }
    let full = jpeg(64, 64);
    let res = upload(
        &project,
        &Uuid::new_v4(),
        &token,
        full[..full.len() / 2].to_vec(),
    );
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // random bytes behind a PNG signature
    let mut fake = b"\x89PNG\r\n\x1a\n".to_vec();
    fake.extend_from_slice(&[7u8; 64]);
    assert_eq!(
        upload(&project, &Uuid::new_v4(), &token, fake).status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // the error text must not leak decoder internals
    let res = upload(&project, &Uuid::new_v4(), &token, full[..20].to_vec());
    let msg = error_of(res);
    assert!(
        msg.len() < 100 && !msg.to_lowercase().contains("png"),
        "{msg}"
    );
}

#[test]
fn test_empty_upload_is_rejected() {
    let (project, token) = project_and_token();
    let res = upload(&project, &Uuid::new_v4(), &token, Vec::new());
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

/// A PNG header that announces `w` x `h` pixels with (almost) no data.
fn bomb_png(w: u32, h: u32) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        let mut input = kind.to_vec();
        input.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&input).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

#[test]
fn test_decompression_bomb_is_rejected_from_the_header() {
    let (project, token) = project_and_token();
    for (w, h) in [(4097, 16), (16, 4097), (30000, 30000), (65535, 65535)] {
        let bomb = bomb_png(w, h);
        assert!(bomb.len() < 100, "a tiny file");
        let res = upload(&project, &Uuid::new_v4(), &token, bomb);
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{w}x{h}");
    }
    // the server is still healthy
    upload_ok(&project, &Uuid::new_v4(), &token, png(8, 8));
}

#[test]
fn test_upload_size_limit_is_2_mib() {
    let (project, token) = project_and_token();
    let limit = 2 * 1024 * 1024;

    // exactly 2 MiB (valid PNG followed by padding) is accepted
    let mut at_limit = png(16, 16);
    at_limit.resize(limit, 0);
    assert_eq!(
        upload(&project, &Uuid::new_v4(), &token, at_limit).status(),
        StatusCode::OK
    );

    // one byte more is 413 with a JSON error
    let mut over = png(16, 16);
    over.resize(limit + 1, 0);
    let res = upload(&project, &Uuid::new_v4(), &token, over);
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(res.json::<Value>().unwrap()["error"].is_string());

    // not announced (chunked)
    let mut over = png(16, 16);
    over.resize(limit + 1, 0);
    let res = request(
        reqwest::Method::POST,
        &image_path(&project, &Uuid::new_v4()),
        Some(&token),
    )
    .body(reqwest::blocking::Body::new(std::io::Cursor::new(over)))
    .send()
    .unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // way too large
    let res = upload(
        &project,
        &Uuid::new_v4(),
        &token,
        vec![0u8; 3 * 1024 * 1024],
    );
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

// ---------------------------------------------------------------------------
// Quotas
// ---------------------------------------------------------------------------

#[test]
fn test_at_most_12_uploads_per_project() {
    let (project, token) = project_and_token();
    for i in 0..12 {
        upload_ok(&project, &Uuid::new_v4(), &token, png(8 + i, 8));
    }
    let res = upload(&project, &Uuid::new_v4(), &token, png(30, 30));
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(error_of(res).contains("image limit reached"));
}

#[test]
fn test_total_bytes_per_project_are_limited() {
    let (project, token) = project_and_token();
    let mut stored = 0i64;
    let mut rejected = false;
    for seed in 1..=6u64 {
        let res = upload(&project, &Uuid::new_v4(), &token, noise_png(800, 800, seed));
        match res.status() {
            StatusCode::OK => {
                stored += res.json::<Value>().unwrap()["bytes"].as_i64().unwrap();
                assert!(stored <= 10 * 1024 * 1024);
            }
            StatusCode::BAD_REQUEST => {
                assert!(error_of(res).contains("storage limit"));
                rejected = true;
                break;
            }
            other => panic!("unexpected {other}"),
        }
    }
    assert!(
        rejected,
        "6 images of about 1.9 MB must exceed 10 MiB (stored {stored})"
    );
}

#[test]
fn test_upload_rate_limit() {
    let (project, token) = project_and_token();
    let id = Uuid::new_v4();
    let source = png(8, 8);
    upload_ok(&project, &id, &token, source.clone());
    // idempotent repeats count as uploads too; 20 per minute and project
    let mut limited = None;
    for _ in 0..50 {
        let res = upload_once(
            &project,
            &id,
            &token,
            source.clone(),
            "application/octet-stream",
        );
        if res.status() == StatusCode::TOO_MANY_REQUESTS {
            limited = Some(res);
            break;
        }
        assert_eq!(res.status(), StatusCode::OK);
    }
    let res = limited.expect("upload rate limit was never hit");
    let retry: u64 = header(&res, "retry-after").parse().unwrap();
    assert!((1..=10).contains(&retry), "Retry-After {retry}");
}

// ---------------------------------------------------------------------------
// References between designs and images
// ---------------------------------------------------------------------------

#[test]
fn test_design_must_reference_existing_images_of_the_same_project() {
    let (token, _) = get_user_1();
    let project_a = create_project();
    let project_b = create_project();
    let image_in_a = Uuid::new_v4();
    upload_ok(&project_a, &image_in_a, &token, png(8, 8));

    // does not exist anywhere
    let res = create_design(
        &project_a,
        &Uuid::new_v4(),
        &token,
        &design_with_upload(&Uuid::new_v4()),
    );
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // exists, but in another project of the same owner
    let res = create_design(
        &project_b,
        &Uuid::new_v4(),
        &token,
        &design_with_upload(&image_in_a),
    );
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // fine in its own project
    create_design_ok(&project_a, &token, &design_with_upload(&image_in_a));

    // a replace that adds a foreign image is refused too
    let design_b = create_design_ok(&project_b, &token, &sample_design());
    let res = patch_design(
        &project_b,
        &design_b,
        &token,
        Some("\"1\""),
        &design_with_upload(&image_in_a),
    );
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn test_get_design_adds_read_only_image_metadata() {
    let (project, token) = project_and_token();
    let image = Uuid::new_v4();
    let meta = upload_ok(&project, &image, &token, png(12, 6));
    let id = create_design_ok(&project, &token, &design_with_upload(&image));

    let got: Value = get_design(&project, &id, &token).json().unwrap();
    let entry = got["images"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == json!(image))
        .unwrap();
    assert_eq!(entry["source"], json!({"type": "upload"}));
    for key in ["content_type", "width", "height", "bytes", "sha256"] {
        assert_eq!(entry[key], meta[key], "{key}");
    }
    // builtin entries carry no metadata
    assert!(got["images"][0].get("sha256").is_none());
}

#[test]
fn test_delete_image_only_when_unreferenced() {
    let (project, token) = project_and_token();
    let image = Uuid::new_v4();
    upload_ok(&project, &image, &token, png(8, 8));
    let design = create_design_ok(&project, &token, &design_with_upload(&image));

    let res = delete_image(&project, &image, &token);
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert!(error_of(res).contains("still used"));
    assert_eq!(get_image(&project, &image, &token).status(), StatusCode::OK);

    // removing the reference from the design deletes the orphan right away
    let res = patch_design(&project, &design, &token, Some("\"1\""), &sample_design());
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        get_image(&project, &image, &token).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete_image(&project, &image, &token).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_unreferenced_upload_can_be_deleted() {
    let (project, token) = project_and_token();
    let image = Uuid::new_v4();
    upload_ok(&project, &image, &token, png(8, 8));
    assert_eq!(
        delete_image(&project, &image, &token).status(),
        StatusCode::OK
    );
    assert_eq!(
        get_image(&project, &image, &token).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_image_shared_by_two_designs_survives_until_the_last_reference_is_gone() {
    let (project, token) = project_and_token();
    let image = Uuid::new_v4();
    upload_ok(&project, &image, &token, png(8, 8));
    let a = create_design_ok(&project, &token, &design_with_upload(&image));
    let b = create_design_ok(&project, &token, &design_with_upload(&image));

    assert_eq!(delete_design(&project, &a, &token).status(), StatusCode::OK);
    assert_eq!(get_image(&project, &image, &token).status(), StatusCode::OK);
    assert_eq!(delete_design(&project, &b, &token).status(), StatusCode::OK);
    assert_eq!(
        get_image(&project, &image, &token).status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn test_other_user_cannot_touch_images() {
    let (project, token) = project_and_token();
    let image = Uuid::new_v4();
    upload_ok(&project, &image, &token, png(8, 8));
    let (stranger, _) = get_user_2();
    assert_eq!(
        get_image(&project, &image, &stranger).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete_image(&project, &image, &stranger).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        upload(&project, &image, &stranger, png(9, 9)).status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(get_image(&project, &image, &token).status(), StatusCode::OK);
}
