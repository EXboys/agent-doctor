//! Shared in-memory image masking, resizing, and JPEG budget encoding for
//! on-demand single-window desktop context captures.

#[cfg(any(target_os = "macos", windows))]
use anyhow::{bail, Result};

#[cfg(any(target_os = "macos", windows))]
pub(crate) const MAX_IMAGE_LONG_EDGE: u32 = 1280;
#[cfg(any(target_os = "macos", windows))]
pub(crate) const MAX_JPEG_BYTES: usize = 512 * 1024;

#[cfg(any(target_os = "macos", windows))]
pub(crate) fn mask_secure_rects(
    img: &mut image::RgbaImage,
    window_frame: Option<(f64, f64, f64, f64)>,
    secure_rects: &[(f64, f64, f64, f64)],
) {
    let Some((wx, wy, ww, wh)) = window_frame else {
        return;
    };
    if ww <= 1.0 || wh <= 1.0 || secure_rects.is_empty() {
        return;
    }
    let sx = f64::from(img.width()) / ww;
    let sy = f64::from(img.height()) / wh;
    for &(rx, ry, rw, rh) in secure_rects {
        let x0 = ((rx - wx) * sx).floor().max(0.0) as u32;
        let y0 = ((ry - wy) * sy).floor().max(0.0) as u32;
        let x1 = (((rx - wx) + rw) * sx).ceil().min(f64::from(img.width())) as u32;
        let y1 = (((ry - wy) + rh) * sy).ceil().min(f64::from(img.height())) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) fn resize_long_edge(img: image::RgbaImage, max_edge: u32) -> image::DynamicImage {
    let dyn_img = image::DynamicImage::ImageRgba8(img);
    if dyn_img.width() <= max_edge && dyn_img.height() <= max_edge {
        return dyn_img;
    }
    dyn_img.resize(max_edge, max_edge, image::imageops::FilterType::Triangle)
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) fn encode_jpeg_under_budget(
    img: &image::DynamicImage,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let rgb = img.to_rgb8();
    for quality in [78u8, 65, 52, 40] {
        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        enc.encode_image(&rgb)?;
        if out.len() <= max_bytes {
            return Ok(out);
        }
    }
    bail!("image exceeded size budget")
}
