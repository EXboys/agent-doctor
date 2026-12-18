//! Shrink a picture before it goes into a model request.
//!
//! Chat attachments and computer screenshots share this path so a retina
//! window shot does not fill the context window as a multi-megabyte PNG.

use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine as _;

/// Formats every vision runtime we send to accepts (DeepSeek, OpenAI, Anthropic).
pub const SENDABLE_IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// Inline images are base64 in the request body; keep well under provider limits.
pub const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

/// Longest edge after we shrink. Enough for charts and screens; matches common API advice.
const MAX_SEND_EDGE: u32 = 1600;
const JPEG_QUALITY: u8 = 85;
/// Already this small and within the edge: leave the file alone.
const SKIP_SHRINK_BYTES: usize = 400 * 1024;

/// Tighter budget for `screen_snapshot` frames so repeated screenshots do not
/// inflate multi-turn model latency.
const MAX_SCREEN_EDGE: u32 = 1280;
const SCREEN_JPEG_QUALITY: u8 = 72;
const SKIP_SCREEN_SHRINK_BYTES: usize = 120 * 1024;

#[derive(Debug, Clone)]
pub struct EncodedImage {
    pub media_type: &'static str,
    pub base64: String,
    /// Pixel size of the bytes we actually send (after shrink).
    pub width: u32,
    pub height: u32,
}

/// `send_pixel / scale = click point`, for the picture the model sees.
pub fn click_scale_for_send(send_pixel_width: u32, point_width: f64) -> Option<f64> {
    if send_pixel_width == 0 || !point_width.is_finite() || point_width <= 0.0 {
        return None;
    }
    Some(send_pixel_width as f64 / point_width)
}

fn json_f64(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|n| n as f64))
        .or_else(|| value.as_u64().map(|n| n as f64))
}

fn round_scale(scale: f64) -> f64 {
    (scale * 1000.0).round() / 1000.0
}

/// Rewrite a `screen_look` / `screen_snapshot` result so `pixel_*` and `scale`
/// match the encoded image. `point_*` stay as clickable coordinates.
pub fn align_screen_shot_for_send(
    result: &mut serde_json::Value,
    send_width: u32,
    send_height: u32,
) {
    if send_width == 0 || send_height == 0 {
        return;
    }
    let point_w = result
        .get("point_width")
        .and_then(json_f64)
        .filter(|v| *v > 0.0);
    let point_h = result
        .get("point_height")
        .and_then(json_f64)
        .filter(|v| *v > 0.0);
    let Some(point_w) = point_w else {
        return;
    };
    let scale = round_scale(send_width as f64 / point_w);
    if let Some(obj) = result.as_object_mut() {
        obj.insert("pixel_width".into(), serde_json::json!(send_width));
        obj.insert("pixel_height".into(), serde_json::json!(send_height));
        obj.insert("scale".into(), serde_json::json!(scale));
    }
    let point_h = point_h.unwrap_or(point_w);
    if let Some(text) = result.get("text").and_then(serde_json::Value::as_str) {
        let rewritten = rewrite_shot_scale_footer(
            text,
            send_width,
            send_height,
            scale,
            point_w.round() as i64,
            point_h.round() as i64,
        );
        if let Some(obj) = result.as_object_mut() {
            obj.insert("text".into(), serde_json::json!(rewritten));
        }
    }
}

fn rewrite_shot_scale_footer(
    text: &str,
    pixel_w: u32,
    pixel_h: u32,
    scale: f64,
    point_w: i64,
    point_h: i64,
) -> String {
    // look_text ends with: Image pixels: WxH. Scale: S.\nClick x,y are points (Pw x Ph)...
    if let Some(idx) = text.find("Image pixels:") {
        let head = text[..idx].trim_end();
        return format!(
            "{head}\nImage pixels: {pixel_w}x{pixel_h}. Scale: {scale}.\nClick x,y are points ({point_w}x{point_h}), not image pixels. Divide a pixel position by the scale."
        );
    }
    text.to_string()
}

/// Whether this path looks like a picture we can send (extension + size).
pub fn is_sendable_image(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    if !SENDABLE_IMAGE_EXTS.contains(&ext.as_str()) {
        return false;
    }
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() <= MAX_IMAGE_BYTES)
}

/// Media type from the file's first bytes (providers check content, not the name).
pub fn sniff_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Read, shrink, and base64-encode a picture for an inline model request.
pub fn encode_image(path: &Path) -> Option<EncodedImage> {
    encode_image_with(path, MAX_SEND_EDGE, JPEG_QUALITY, SKIP_SHRINK_BYTES, false)
}

/// Read, shrink, and base64-encode a computer screenshot with a tighter size
/// budget (`1280px`, JPEG quality `72`, opaque JPEG instead of RGBA PNG).
pub fn encode_screen_image(path: &Path) -> Option<EncodedImage> {
    encode_image_with(
        path,
        MAX_SCREEN_EDGE,
        SCREEN_JPEG_QUALITY,
        SKIP_SCREEN_SHRINK_BYTES,
        true,
    )
}

fn encode_image_with(
    path: &Path,
    max_edge: u32,
    jpeg_quality: u8,
    skip_bytes: usize,
    force_jpeg: bool,
) -> Option<EncodedImage> {
    let (bytes, media_type, width, height) =
        load_for_send_with(path, max_edge, jpeg_quality, skip_bytes, force_jpeg)?;
    Some(EncodedImage {
        media_type,
        base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
        width,
        height,
    })
}

/// Read and shrink a picture. Returns bytes ready to put on the wire plus
/// the pixel size of those bytes.
pub fn load_for_send(path: &Path) -> Option<(Vec<u8>, &'static str, u32, u32)> {
    load_for_send_with(path, MAX_SEND_EDGE, JPEG_QUALITY, SKIP_SHRINK_BYTES, false)
}

fn load_for_send_with(
    path: &Path,
    max_edge: u32,
    jpeg_quality: u8,
    skip_bytes: usize,
    force_jpeg: bool,
) -> Option<(Vec<u8>, &'static str, u32, u32)> {
    if !is_sendable_image(path) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let media = sniff_media_type(&bytes)?;
    Some(shrink_bytes(
        &bytes,
        media,
        max_edge,
        jpeg_quality,
        skip_bytes,
        force_jpeg,
    ))
}

/// Shrink to a temp file when the bytes change. Caller keeps the temp file alive.
pub fn write_shrunk(path: &Path) -> Option<(PathBuf, Option<tempfile::NamedTempFile>)> {
    let (bytes, media, _, _) = load_for_send(path)?;
    let original = std::fs::read(path).ok()?;
    if bytes == original {
        return Some((path.to_path_buf(), None));
    }
    let ext = match media {
        "image/jpeg" => ".jpg",
        "image/png" => ".png",
        "image/webp" => ".webp",
        "image/gif" => ".gif",
        _ => ".jpg",
    };
    let mut tmp = tempfile::Builder::new()
        .prefix("ad-ask-")
        .suffix(ext)
        .tempfile()
        .ok()?;
    tmp.write_all(&bytes).ok()?;
    Some((tmp.path().to_path_buf(), Some(tmp)))
}

fn image_size(bytes: &[u8]) -> (u32, u32) {
    image::load_from_memory(bytes)
        .map(|img| (img.width(), img.height()))
        .unwrap_or((0, 0))
}

fn shrink_bytes(
    bytes: &[u8],
    media: &'static str,
    max_edge: u32,
    jpeg_quality: u8,
    skip_bytes: usize,
    force_jpeg: bool,
) -> (Vec<u8>, &'static str, u32, u32) {
    match try_shrink(bytes, media, max_edge, jpeg_quality, skip_bytes, force_jpeg) {
        Some(out) => out,
        None => {
            let (w, h) = image_size(bytes);
            (bytes.to_vec(), media, w, h)
        }
    }
}

fn try_shrink(
    bytes: &[u8],
    media: &'static str,
    max_edge: u32,
    jpeg_quality: u8,
    skip_bytes: usize,
    force_jpeg: bool,
) -> Option<(Vec<u8>, &'static str, u32, u32)> {
    // Animated GIF: leave it. Re-encoding drops frames and often grows the file.
    if media == "image/gif" {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    let (orig_w, orig_h) = (img.width(), img.height());
    if bytes.len() <= skip_bytes && orig_w <= max_edge && orig_h <= max_edge {
        return None;
    }
    let resized = if orig_w > max_edge || orig_h > max_edge {
        img.resize(max_edge, max_edge, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let keep_png = !force_jpeg && media == "image/png" && resized.color().has_alpha();
    let out = if keep_png {
        encode_png(&resized)?
    } else {
        encode_jpeg(&resized.to_rgb8(), jpeg_quality)?
    };
    let out_media = if keep_png { "image/png" } else { "image/jpeg" };
    if out.len() >= bytes.len() && resized.width() == orig_w && resized.height() == orig_h {
        return None;
    }
    Some((out, out_media, resized.width(), resized.height()))
}

fn encode_png(img: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

fn encode_jpeg(rgb: &image::RgbImage, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    encoder
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_png_by_content_and_skips_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]).unwrap();
        let encoded = encode_image(&png).expect("png");
        assert_eq!(encoded.media_type, "image/png");
        assert!(!encoded.base64.is_empty());

        let fake = dir.path().join("fake.jpg");
        std::fs::write(&fake, b"not an image").unwrap();
        assert!(encode_image(&fake).is_none());

        let heic = dir.path().join("photo.heic");
        std::fs::write(&heic, b"x").unwrap();
        assert!(!is_sendable_image(&heic));
    }

    #[test]
    fn shrinks_oversized_rgb_to_jpeg() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.png");
        let mut img = image::RgbImage::new(1800, 1200);
        for (i, pixel) in img.pixels_mut().enumerate() {
            let n = (i % 251) as u8;
            *pixel = image::Rgb([n, n.wrapping_mul(3), 180]);
        }
        img.save(&path).unwrap();
        let orig = std::fs::metadata(&path).unwrap().len();
        let encoded = encode_image(&path).expect("enc");
        assert_eq!(encoded.media_type, "image/jpeg");
        assert!(encoded.width > 0 && encoded.width <= MAX_SEND_EDGE);
        assert!(encoded.height > 0 && encoded.height <= MAX_SEND_EDGE);
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&encoded.base64)
            .unwrap();
        assert!(
            raw.len() < orig as usize,
            "shrunk {} vs orig {orig}",
            raw.len()
        );
        let decoded = image::load_from_memory(&raw).unwrap();
        assert_eq!(decoded.width(), encoded.width);
        assert_eq!(decoded.height(), encoded.height);

        let prepared = write_shrunk(&path).expect("write");
        assert!(prepared.1.is_some(), "oversized rgb must write a temp file");
        assert_ne!(prepared.0, path);
    }

    #[test]
    fn aligned_scale_keeps_pixel_div_scale_equal_to_point() {
        // Retina capture: 2880×1800 px at scale 2 → 1440×900 points.
        // After shrink to 1600×1000, scale must become 1600/1440 so that
        // 800 (mid of sent image) / scale = 720 (mid of point space).
        let scale = click_scale_for_send(1600, 1440.0).unwrap();
        assert!((800.0 / scale - 720.0).abs() < 0.01);
        assert!((1600.0 / scale - 1440.0).abs() < 0.01);

        let mut result = serde_json::json!({
            "text": "Rows…\n\nScreenshot file: /tmp/a.png\nImage pixels: 2880x1800. Scale: 2.\nClick x,y are points (1440x900), not image pixels. Divide a pixel position by the scale.",
            "image": "/tmp/a.png",
            "pixel_width": 2880,
            "pixel_height": 1800,
            "scale": 2.0,
            "point_width": 1440,
            "point_height": 900,
        });
        align_screen_shot_for_send(&mut result, 1600, 1000);
        assert_eq!(result["pixel_width"], 1600);
        assert_eq!(result["pixel_height"], 1000);
        assert_eq!(result["point_width"], 1440);
        assert_eq!(result["point_height"], 900);
        let aligned = result["scale"].as_f64().unwrap();
        assert!((aligned - 1600.0 / 1440.0).abs() < 0.002);
        let text = result["text"].as_str().unwrap();
        assert!(text.contains("Image pixels: 1600x1000"));
        assert!(text.contains(&format!("Scale: {aligned}")));
        assert!(text.contains("points (1440x900)"));
    }
}
