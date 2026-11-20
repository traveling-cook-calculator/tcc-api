//! Validation and re-encoding of uploaded images.
//!
//! The upload is never passed through. The type is derived from the bytes
//! (magic bytes, confirmed by decoding), the header is checked *before* any
//! pixel is decoded (decompression bombs), and the image is written anew as
//! PNG or JPEG. This drops everything that is not pixel data: EXIF (GPS, device
//! data, timestamps), ICC profiles, comments, appended data and polyglot
//! tricks. The EXIF orientation is applied to the pixels first, so the image
//! does not turn sideways when the tag is gone.
//!
//! This code is CPU and memory hungry and parses hostile input. Callers run it
//! on the blocking pool behind a semaphore and a timeout.

use std::io::Cursor;

use image::{
    DynamicImage, ImageDecoder, Limits,
    codecs::{
        jpeg::{JpegDecoder, JpegEncoder},
        png::{CompressionType, FilterType, PngDecoder, PngEncoder},
        webp::WebPDecoder,
    },
};
use sha2::{Digest, Sha256};

use crate::domain::design::MAX_IMAGE_BYTES;

/// Maximum width/height of an upload in pixels.
pub const MAX_DIMENSION: u32 = 4096;
/// Maximum number of pixels (16 megapixels).
pub const MAX_PIXELS: u64 = 16 * 1024 * 1024;
/// Memory budget of the decoder (a 16 MP RGBA image needs 64 MiB).
const MAX_DECODE_ALLOC: u64 = 192 * 1024 * 1024;
const JPEG_QUALITY: u8 = 90;

#[derive(Debug, PartialEq, Eq)]
pub enum ImageError {
    Empty,
    /// The input is larger than the upload limit.
    TooLarge,
    /// Not PNG, JPEG or WebP (SVG, HTML, PDF, ZIP, GIF, ICO, ...).
    UnsupportedType,
    /// Animated PNG/WebP.
    Animated,
    /// Dimensions or pixel count exceed the limits.
    Dimensions,
    /// Truncated, corrupt or otherwise not decodable.
    Corrupt,
    /// The re-encoded image does not fit into the size limit.
    EncodedTooLarge,
    /// Unexpected internal failure while encoding.
    Internal,
}

#[derive(Debug)]
pub struct ProcessedImage {
    pub data: Vec<u8>,
    pub content_type: &'static str,
    pub width: u32,
    pub height: u32,
    /// SHA-256 (hex) of the stored, re-encoded bytes.
    pub sha256: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Png,
    Jpeg,
    WebP,
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Determines the type from the leading bytes only. The client-supplied
/// `Content-Type` and file name are never used.
fn sniff(data: &[u8]) -> Option<Kind> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Kind::Png)
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Kind::Jpeg)
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some(Kind::WebP)
    } else {
        None
    }
}

pub fn process_upload(data: &[u8]) -> Result<ProcessedImage, ImageError> {
    if data.is_empty() {
        return Err(ImageError::Empty);
    }
    if data.len() > MAX_IMAGE_BYTES {
        return Err(ImageError::TooLarge);
    }
    let kind = sniff(data).ok_or(ImageError::UnsupportedType)?;

    match kind {
        Kind::Png => {
            let decoder = PngDecoder::new(Cursor::new(data)).map_err(|_| ImageError::Corrupt)?;
            if decoder.is_apng().map_err(|_| ImageError::Corrupt)? {
                return Err(ImageError::Animated);
            }
            reencode(decoder, kind)
        }
        Kind::Jpeg => {
            let decoder = JpegDecoder::new(Cursor::new(data)).map_err(|_| ImageError::Corrupt)?;
            reencode(decoder, kind)
        }
        Kind::WebP => {
            let decoder = WebPDecoder::new(Cursor::new(data)).map_err(|_| ImageError::Corrupt)?;
            if decoder.has_animation() {
                return Err(ImageError::Animated);
            }
            reencode(decoder, kind)
        }
    }
}

fn reencode<D: ImageDecoder>(mut decoder: D, kind: Kind) -> Result<ProcessedImage, ImageError> {
    // 1. Header only: check the size before anything is decoded.
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(ImageError::Dimensions);
    }
    let has_alpha = decoder.color_type().has_alpha();

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    decoder
        .set_limits(limits)
        .map_err(|_| ImageError::Dimensions)?;

    // 2. Read the orientation *before* the metadata is dropped.
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);

    // 3. Decode the pixels (this is what confirms the type).
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| ImageError::Corrupt)?;
    img.apply_orientation(orientation);
    let (out_w, out_h) = (img.width(), img.height());

    // 4. Write a fresh file. JPEG stays JPEG, everything else becomes PNG.
    let mut out = Vec::new();
    let content_type = match kind {
        Kind::Jpeg => {
            let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
            let encoder = JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY);
            rgb.write_with_encoder(encoder)
                .map_err(|_| ImageError::Internal)?;
            "image/jpeg"
        }
        Kind::Png | Kind::WebP => {
            let pixels = if has_alpha {
                DynamicImage::ImageRgba8(img.to_rgba8())
            } else {
                DynamicImage::ImageRgb8(img.to_rgb8())
            };
            let encoder = PngEncoder::new_with_quality(
                &mut out,
                CompressionType::Default,
                FilterType::Adaptive,
            );
            pixels
                .write_with_encoder(encoder)
                .map_err(|_| ImageError::Internal)?;
            "image/png"
        }
    };

    if out.len() > MAX_IMAGE_BYTES {
        return Err(ImageError::EncodedTooLarge);
    }
    Ok(ProcessedImage {
        sha256: sha256_hex(&out),
        data: out,
        content_type,
        width: out_w,
        height: out_h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb, Rgba};

    fn png_rgb(w: u32, h: u32) -> Vec<u8> {
        let img: ImageBuffer<Rgb<u8>, _> =
            ImageBuffer::from_fn(w, h, |x, y| Rgb([(x % 256) as u8, (y % 256) as u8, 7]));
        let mut out = Vec::new();
        DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn png_rgba(w: u32, h: u32) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, _> =
            ImageBuffer::from_fn(w, h, |x, _| Rgba([200, 10, 10, (x % 256) as u8]));
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img: ImageBuffer<Rgb<u8>, _> =
            ImageBuffer::from_fn(w, h, |x, y| Rgb([(x % 256) as u8, (y % 256) as u8, 7]));
        let mut out = Vec::new();
        DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
            .unwrap();
        out
    }

    /// Inserts an APP1/EXIF segment with GPS-looking text and an orientation
    /// tag directly after the SOI marker.
    fn jpeg_with_exif(base: &[u8], orientation: u16) -> Vec<u8> {
        let mut tiff: Vec<u8> = Vec::new();
        tiff.extend_from_slice(b"MM\x00\x2a\x00\x00\x00\x08");
        // IFD0 with one entry: Orientation (0x0112), SHORT, count 1
        tiff.extend_from_slice(&[0x00, 0x01]);
        tiff.extend_from_slice(&[0x01, 0x12, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01]);
        tiff.extend_from_slice(&orientation.to_be_bytes());
        tiff.extend_from_slice(&[0x00, 0x00]);
        tiff.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        tiff.extend_from_slice(b"GPSLatitude=52.5200N SECRET-MARKER");
        let mut seg = Vec::new();
        seg.extend_from_slice(b"Exif\0\0");
        seg.extend_from_slice(&tiff);
        let len = (seg.len() + 2) as u16;
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&seg);
        out.extend_from_slice(&base[2..]);
        out
    }

    fn contains(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn png_is_reencoded_as_png() {
        let out = process_upload(&png_rgb(40, 30)).unwrap();
        assert_eq!(out.content_type, "image/png");
        assert_eq!((out.width, out.height), (40, 30));
        assert!(out.data.starts_with(b"\x89PNG"));
        assert_eq!(out.sha256, sha256_hex(&out.data));
        assert_eq!(out.sha256.len(), 64);
    }

    #[test]
    fn alpha_is_kept() {
        let out = process_upload(&png_rgba(10, 10)).unwrap();
        let decoded = image::load_from_memory(&out.data).unwrap();
        assert!(decoded.color().has_alpha());
    }

    #[test]
    fn jpeg_is_reencoded_as_jpeg() {
        let out = process_upload(&jpeg(32, 32)).unwrap();
        assert_eq!(out.content_type, "image/jpeg");
        assert!(out.data.starts_with(&[0xFF, 0xD8, 0xFF]));
    }

    #[test]
    fn webp_becomes_png() {
        // lossless WebP created with the image crate's encoder
        let img = DynamicImage::ImageRgba8(ImageBuffer::from_fn(12, 12, |x, y| {
            Rgba([x as u8 * 10, y as u8 * 10, 0, 255])
        }));
        let mut webp = Vec::new();
        img.write_to(&mut Cursor::new(&mut webp), image::ImageFormat::WebP)
            .unwrap();
        let out = process_upload(&webp).unwrap();
        assert_eq!(out.content_type, "image/png");
        assert_eq!((out.width, out.height), (12, 12));
    }

    #[test]
    fn exif_is_stripped() {
        let with_exif = jpeg_with_exif(&jpeg(32, 32), 1);
        assert!(contains(&with_exif, b"SECRET-MARKER"));
        let out = process_upload(&with_exif).unwrap();
        assert!(!contains(&out.data, b"SECRET-MARKER"));
        assert!(!contains(&out.data, b"Exif"));
        assert!(!contains(&out.data, b"GPS"));
    }

    #[test]
    fn exif_orientation_is_applied_to_the_pixels() {
        // Orientation 6 = rotate 90 degrees: a 40x20 image becomes 20x40.
        let with_exif = jpeg_with_exif(&jpeg(40, 20), 6);
        let out = process_upload(&with_exif).unwrap();
        assert_eq!((out.width, out.height), (20, 40));
        let decoded = image::load_from_memory(&out.data).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (20, 40));
    }

    #[test]
    fn trailing_data_is_dropped() {
        let mut data = png_rgb(8, 8);
        data.extend_from_slice(b"<script>alert(1)</script>PK\x03\x04TRAILER-MARKER");
        let out = process_upload(&data).unwrap();
        assert!(!contains(&out.data, b"TRAILER-MARKER"));
    }

    #[test]
    fn text_chunks_are_dropped() {
        // PNG with a tEXt chunk inserted after IHDR
        let base = png_rgb(8, 8);
        let ihdr_end = 8 + 8 + 13 + 4;
        let mut chunk = Vec::new();
        let payload = b"Comment\0SECRET-COMMENT";
        chunk.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"tEXt");
        chunk.extend_from_slice(payload);
        let mut crc_input = b"tEXt".to_vec();
        crc_input.extend_from_slice(payload);
        chunk.extend_from_slice(&crc32(&crc_input).to_be_bytes());
        let mut data = base[..ihdr_end].to_vec();
        data.extend_from_slice(&chunk);
        data.extend_from_slice(&base[ihdr_end..]);
        assert!(contains(&data, b"SECRET-COMMENT"));
        let out = process_upload(&data).unwrap();
        assert!(!contains(&out.data, b"SECRET-COMMENT"));
    }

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

    #[test]
    fn rejects_non_images() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            (
                "svg",
                b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>"
                    .to_vec(),
            ),
            ("svg xml", b"<?xml version=\"1.0\"?><svg/>".to_vec()),
            (
                "html",
                b"<!DOCTYPE html><html><script>alert(1)</script></html>".to_vec(),
            ),
            ("pdf", b"%PDF-1.7\n1 0 obj\n".to_vec()),
            ("zip", b"PK\x03\x04\x14\x00\x00\x00".to_vec()),
            ("gif", b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec()),
            ("ico", b"\x00\x00\x01\x00\x01\x00\x10\x10".to_vec()),
            ("tiff", b"II*\x00\x08\x00\x00\x00".to_vec()),
            ("bmp", b"BM\x1e\x00\x00\x00\x00\x00".to_vec()),
            ("heic", b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00".to_vec()),
            ("text", b"hello world".to_vec()),
        ];
        for (name, data) in cases {
            assert_eq!(
                process_upload(&data).unwrap_err(),
                ImageError::UnsupportedType,
                "{name}"
            );
        }
    }

    #[test]
    fn rejects_empty_and_oversized() {
        assert_eq!(process_upload(&[]).unwrap_err(), ImageError::Empty);
        let mut big = png_rgb(8, 8);
        big.resize(MAX_IMAGE_BYTES + 1, 0);
        assert_eq!(process_upload(&big).unwrap_err(), ImageError::TooLarge);
    }

    #[test]
    fn exactly_at_the_size_limit_is_not_too_large() {
        // 2 MB of input is fine as long as it decodes (padding after IEND is ignored)
        let mut data = png_rgb(8, 8);
        data.resize(MAX_IMAGE_BYTES, 0);
        assert!(process_upload(&data).is_ok());
    }

    #[test]
    fn rejects_truncated_files() {
        let full = png_rgb(64, 64);
        for cut in [9, 20, full.len() / 2, full.len() - 5] {
            let res = process_upload(&full[..cut]);
            assert!(res.is_err(), "cut at {cut}");
        }
        let full = jpeg(64, 64);
        for cut in [3, 50, full.len() / 2] {
            assert!(process_upload(&full[..cut]).is_err(), "jpeg cut at {cut}");
        }
        assert!(process_upload(b"RIFF\x00\x00\x00\x00WEBP").is_err());
    }

    /// Builds a valid PNG header for a huge, but tiny-on-disk image: the pixel
    /// data is a single run of zeros that deflates to a few kilobytes.
    fn bomb_png(w: u32, h: u32) -> Vec<u8> {
        use std::io::Write;
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 0, 0, 0, 0]); // 8 bit grayscale
        push_chunk(&mut out, b"IHDR", &ihdr);
        // A truncated/empty IDAT is enough: the header check must fire first.
        let mut z = Vec::new();
        z.write_all(&[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01])
            .unwrap();
        push_chunk(&mut out, b"IDAT", &z);
        push_chunk(&mut out, b"IEND", &[]);
        out
    }

    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        let mut crc_in = kind.to_vec();
        crc_in.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_in).to_be_bytes());
    }

    #[test]
    fn rejects_huge_dimensions_before_decoding() {
        for (w, h) in [
            (4097, 10),
            (10, 4097),
            (60000, 60000),
            (4096, 4096 + 1),
            (u32::MAX >> 1, 1),
        ] {
            let data = bomb_png(w, h);
            assert!(data.len() < 200);
            assert_eq!(
                process_upload(&data).unwrap_err(),
                ImageError::Dimensions,
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn pixel_budget_is_16_megapixels() {
        // 4096 x 4096 = 16 MP is allowed by the header check, 4096 x 4097 is not.
        let data = bomb_png(4096, 4097);
        assert_eq!(process_upload(&data).unwrap_err(), ImageError::Dimensions);
    }

    #[test]
    fn rejects_animated_png() {
        // acTL chunk marks an APNG; it must be placed before IDAT.
        let base = png_rgb(8, 8);
        let ihdr_end = 8 + 8 + 13 + 4;
        let mut actl = Vec::new();
        push_chunk(&mut actl, b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]);
        let mut data = base[..ihdr_end].to_vec();
        data.extend_from_slice(&actl);
        data.extend_from_slice(&base[ihdr_end..]);
        let res = process_upload(&data);
        assert!(
            matches!(res, Err(ImageError::Animated) | Err(ImageError::Corrupt)),
            "{res:?}"
        );
    }

    #[test]
    fn rejects_animated_webp() {
        // VP8X header with the animation flag set
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"WEBP");
        data.extend_from_slice(b"VP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.extend_from_slice(&[0x02, 0, 0, 0]); // flags: animation
        data.extend_from_slice(&[7, 0, 0]); // canvas width - 1
        data.extend_from_slice(&[7, 0, 0]); // canvas height - 1
        let riff_len = (data.len() - 8) as u32;
        data[4..8].copy_from_slice(&riff_len.to_le_bytes());
        assert!(process_upload(&data).is_err());
    }

    #[test]
    fn polyglot_with_leading_script_is_rejected() {
        let mut data = b"<script>alert(1)</script>".to_vec();
        data.extend_from_slice(&png_rgb(8, 8));
        assert_eq!(
            process_upload(&data).unwrap_err(),
            ImageError::UnsupportedType
        );
    }

    #[test]
    fn same_input_gives_same_output() {
        let data = png_rgb(30, 30);
        let a = process_upload(&data).unwrap();
        let b = process_upload(&data).unwrap();
        assert_eq!(a.sha256, b.sha256);
    }
}
