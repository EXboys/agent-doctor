//! Pluggable visual UI element grounder for icon-only and custom-drawn controls.
//!
//! Sits alongside AX/UIA and OCR in the Unified Desktop World State pipeline:
//! - Only triggers on demand when AX + OCR controls are sparse (`< 25`) or when
//!   the previous click produced no visual change (`visual_changed: false`).
//! - External backends (e.g. a local ONNX icon detector like OmniParser/YOLO or
//!   a dedicated grounding VLM) can be plugged in via [`register_grounder`]
//!   without touching any platform or agent loop code.
//! - Ships with a zero-dependency [`LocalIconGrounder`] fallback that detects
//!   compact, high-contrast icon candidates in < 15 ms using edge-grid BFS.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};

/// Trigger visual grounding when AX + OCR yielded fewer than this many controls.
pub const GROUND_SPARSE_THRESHOLD: usize = 25;
/// Maximum number of icon rows appended per snapshot to keep token cost bounded.
const MAX_ICON_ROWS: usize = 16;
/// Suppress an icon candidate whose center is within this distance (pt) of an
/// existing AX or OCR control.
const DEDUPE_RADIUS_PT: f64 = 18.0;

/// An already-known AX or OCR control in snapshot point space.
#[derive(Debug, Clone)]
pub struct GroundAnchor {
    pub label: String,
    pub x: f64,
    pub y: f64,
}

/// One visually grounded UI element in normalized `[0.0..=1.0]` image space.
#[derive(Debug, Clone)]
pub struct GroundedBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub label: String,
    pub kind: String,
    pub confidence: f32,
}

/// Pluggable visual element grounder interface.
pub trait VisualGrounder: Send + Sync {
    fn name(&self) -> &'static str;
    fn detect(&self, image_path: &Path, existing: &[GroundAnchor]) -> Vec<GroundedBox>;
}

static CUSTOM_GROUNDER: OnceLock<RwLock<Option<Box<dyn VisualGrounder>>>> = OnceLock::new();
static LAST_CLICK_UNCHANGED: AtomicBool = AtomicBool::new(false);

fn slot() -> &'static RwLock<Option<Box<dyn VisualGrounder>>> {
    CUSTOM_GROUNDER.get_or_init(|| RwLock::new(None))
}

/// Plug in a custom visual grounder (e.g. ONNX OmniParser or grounding VLM).
pub fn register_grounder(grounder: Box<dyn VisualGrounder>) {
    if let Ok(mut guard) = slot().write() {
        *guard = Some(grounder);
    }
}

/// Name of the currently active grounder backend.
pub fn active_grounder_name() -> &'static str {
    if let Ok(guard) = slot().read() {
        if let Some(custom) = guard.as_ref() {
            return custom.name();
        }
    }
    "local-icon-edge"
}

/// Record whether the latest click produced no visible change so the next
/// `screen_look` triggers visual grounding even on denser AX screens.
pub(crate) fn note_last_click_unchanged(unchanged: bool) {
    LAST_CLICK_UNCHANGED.store(unchanged, Ordering::Relaxed);
}

fn take_click_unchanged_flag() -> bool {
    LAST_CLICK_UNCHANGED.swap(false, Ordering::Relaxed)
}

/// Parse existing 4-column control rows (`role\tlabel\tx\ty`) from a snapshot body.
pub fn parse_existing_anchors(body: &str) -> Vec<GroundAnchor> {
    let mut anchors = Vec::new();
    for line in body.lines() {
        let mut parts = line.split('\t');
        let role = parts.next().unwrap_or("").trim();
        if !matches!(
            role,
            "button" | "text field" | "text" | "row" | "ocr" | "icon"
        ) {
            continue;
        }
        let label = parts.next().unwrap_or("").trim().to_string();
        let x: f64 = parts
            .next()
            .unwrap_or("")
            .trim()
            .parse()
            .unwrap_or(f64::NAN);
        let y: f64 = parts
            .next()
            .unwrap_or("")
            .trim()
            .parse()
            .unwrap_or(f64::NAN);
        if !label.is_empty() && x.is_finite() && y.is_finite() {
            anchors.push(GroundAnchor { label, x, y });
        }
    }
    anchors
}

/// On-demand visual icon grounding: merges `icon\t<label>\t<x>\t<y>` rows into
/// `body` when AX+OCR controls are sparse or the previous click saw no visual
/// change. Returns `body` unchanged when grounding is not needed or finds nothing.
pub fn merge_grounded_icons(body: &str, image_path: &Path, points: (i64, i64)) -> String {
    let force = take_click_unchanged_flag();
    let existing = parse_existing_anchors(body);
    if !force && existing.len() >= GROUND_SPARSE_THRESHOLD {
        return body.to_string();
    }
    let boxes = detect_with_active(image_path, &existing);
    if boxes.is_empty() {
        return body.to_string();
    }
    let w = points.0.max(1) as f64;
    let h = points.1.max(1) as f64;
    let mut merged = body.to_string();
    if !merged.is_empty() && !merged.ends_with('\n') {
        merged.push('\n');
    }
    let mut added = 0usize;
    let mut accepted: Vec<(f64, f64)> = existing.iter().map(|a| (a.x, a.y)).collect();
    for item in boxes {
        if added >= MAX_ICON_ROWS || item.confidence < 0.35 {
            continue;
        }
        let cx = ((item.x + item.width * 0.5) * w).clamp(0.0, w);
        let cy = ((item.y + item.height * 0.5) * h).clamp(0.0, h);
        let too_close = accepted
            .iter()
            .any(|(ax, ay)| (ax - cx).hypot(ay - cy) < DEDUPE_RADIUS_PT);
        if too_close {
            continue;
        }
        let label = item.label.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            continue;
        }
        let role = if item.kind.trim().is_empty() {
            "icon"
        } else {
            item.kind.trim()
        };
        merged.push_str(&format!(
            "{role}\t{label}\t{}\t{}\n",
            cx.round() as i64,
            cy.round() as i64
        ));
        accepted.push((cx, cy));
        added += 1;
    }
    merged
}

fn detect_with_active(image_path: &Path, existing: &[GroundAnchor]) -> Vec<GroundedBox> {
    if let Ok(guard) = slot().read() {
        if let Some(custom) = guard.as_ref() {
            return custom.detect(image_path, existing);
        }
    }
    LocalIconGrounder.detect(image_path, existing)
}

/// Zero-dependency built-in fallback grounder that locates compact, high-contrast
/// icon candidates (toolbar buttons, close/add/settings icons) on a downscaled
/// edge grid.
pub struct LocalIconGrounder;

impl VisualGrounder for LocalIconGrounder {
    fn name(&self) -> &'static str {
        "local-icon-edge"
    }

    fn detect(&self, image_path: &Path, _existing: &[GroundAnchor]) -> Vec<GroundedBox> {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            detect_local_icons(image_path)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = image_path;
            Vec::new()
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn detect_local_icons(image_path: &Path) -> Vec<GroundedBox> {
    let Ok(img) = image::open(image_path) else {
        return Vec::new();
    };
    let gray = img.to_luma8();
    let (orig_w, orig_h) = gray.dimensions();
    if orig_w < 32 || orig_h < 32 {
        return Vec::new();
    }
    let target_w = orig_w.min(480);
    let target_h = ((orig_h as f64 * target_w as f64) / orig_w as f64)
        .round()
        .max(32.0) as u32;
    let small = if target_w < orig_w {
        image::imageops::resize(
            &gray,
            target_w,
            target_h,
            image::imageops::FilterType::Triangle,
        )
    } else {
        gray
    };
    let (w, h) = small.dimensions();
    let raw = small.as_raw();

    // Coarse 6x6 cell grid of strong edge pixels.
    let cell = 6u32;
    let gw = (w / cell) as usize;
    let gh = (h / cell) as usize;
    if gw < 4 || gh < 4 {
        return Vec::new();
    }
    let mut active = vec![false; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            let mut strong = 0u32;
            let x0 = (gx as u32 * cell).max(1);
            let y0 = (gy as u32 * cell).max(1);
            let x1 = ((gx as u32 + 1) * cell).min(w - 1);
            let y1 = ((gy as u32 + 1) * cell).min(h - 1);
            for y in y0..y1 {
                let row = (y * w) as usize;
                let up = ((y - 1) * w) as usize;
                let dn = ((y + 1) * w) as usize;
                for x in x0..x1 {
                    let xi = x as usize;
                    let dx = (raw[row + xi + 1] as i32 - raw[row + xi - 1] as i32).abs();
                    let dy = (raw[dn + xi] as i32 - raw[up + xi] as i32).abs();
                    if dx + dy >= 65 {
                        strong += 1;
                    }
                }
            }
            if strong >= 4 {
                active[gy * gw + gx] = true;
            }
        }
    }

    // Connected-component BFS over active cells.
    let mut visited = vec![false; gw * gh];
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    for sy in 0..gh {
        for sx in 0..gw {
            let idx = sy * gw + sx;
            if !active[idx] || visited[idx] {
                continue;
            }
            visited[idx] = true;
            queue.push_back((sx, sy));
            let mut min_x = sx;
            let mut max_x = sx;
            let mut min_y = sy;
            let mut max_y = sy;
            let mut count = 0usize;
            while let Some((cx, cy)) = queue.pop_front() {
                count += 1;
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);
                for (nx, ny) in [
                    (cx.wrapping_sub(1), cy),
                    (cx + 1, cy),
                    (cx, cy.wrapping_sub(1)),
                    (cx, cy + 1),
                ] {
                    if nx < gw && ny < gh {
                        let nidx = ny * gw + nx;
                        if active[nidx] && !visited[nidx] {
                            visited[nidx] = true;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }
            let bw = max_x - min_x + 1;
            let bh = max_y - min_y + 1;
            // Compact icon-sized component: 2..=6 cells wide/tall (~12..36px on 480w grid).
            if !(2..=6).contains(&bw) || !(2..=6).contains(&bh) {
                continue;
            }
            let aspect = bw as f64 / bh as f64;
            if !(0.45..=2.2).contains(&aspect) {
                continue;
            }
            let fill = count as f32 / (bw * bh) as f32;
            if fill < 0.25 {
                continue;
            }
            let nx = (min_x as f64 * cell as f64) / w as f64;
            let ny = (min_y as f64 * cell as f64) / h as f64;
            let nw = (bw as f64 * cell as f64) / w as f64;
            let nh = (bh as f64 * cell as f64) / h as f64;
            let label = zone_label(nx + nw * 0.5, ny + nh * 0.5);
            out.push(GroundedBox {
                x: nx,
                y: ny,
                width: nw,
                height: nh,
                label,
                kind: "icon".to_string(),
                confidence: (0.4 + fill * 0.5).min(0.95),
            });
        }
    }
    // Prefer top-to-bottom, left-to-right reading order.
    out.sort_by(|a, b| {
        a.y.total_cmp(&b.y)
            .then_with(|| a.x.total_cmp(&b.x))
            .then_with(|| b.confidence.total_cmp(&a.confidence))
    });
    out
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn zone_label(cx: f64, cy: f64) -> String {
    if cy < 0.14 {
        if cx < 0.25 {
            "icon(top-left)".to_string()
        } else if cx > 0.75 {
            "icon(top-right)".to_string()
        } else {
            "icon(toolbar)".to_string()
        }
    } else if cy > 0.86 {
        "icon(bottom-bar)".to_string()
    } else if cx < 0.14 {
        "icon(left-rail)".to_string()
    } else if cx > 0.86 {
        "icon(right-rail)".to_string()
    } else {
        "icon".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_existing_anchors_reads_ax_ocr_and_icon_rows() {
        let body =
            "button\t发送\t100\t200\nocr\t搜索\t50\t40\nicon\ticon(toolbar)\t30\t20\nheader line\n";
        let anchors = parse_existing_anchors(body);
        assert_eq!(anchors.len(), 3);
        assert_eq!(anchors[0].label, "发送");
        assert_eq!(anchors[2].label, "icon(toolbar)");
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn local_icon_grounder_detects_compact_icon_and_dedupes_existing() {
        let mut img = image::GrayImage::from_pixel(360, 240, image::Luma([245u8]));
        // Draw two crisp 24x24 dark icon squares in the toolbar.
        for y in 16..40 {
            for x in 20..44 {
                if x == 20 || x == 43 || y == 16 || y == 39 || (x - 20) == (y - 16) {
                    img.put_pixel(x, y, image::Luma([20u8]));
                }
            }
            for x in 300..324 {
                if x == 300 || x == 323 || y == 16 || y == 39 || (x - 300) == (y - 16) {
                    img.put_pixel(x, y, image::Luma([20u8]));
                }
            }
        }
        let path = std::env::temp_dir().join(format!(
            "agent-doctor-grounder-test-{}.png",
            std::process::id()
        ));
        img.save(&path).expect("save test png");

        let body = "button\tLeftBtn\t32\t28\n";
        let merged = merge_grounded_icons(body, &path, (360, 240));
        let _ = std::fs::remove_file(&path);

        // The left icon overlaps LeftBtn (32, 28) and should be deduped;
        // the right icon (~312, 28) should be appended as an icon row.
        assert!(merged.contains("button\tLeftBtn\t32\t28"));
        assert!(merged.contains("icon\ticon(top-right)\t"), "got:\n{merged}");
        assert!(!merged.contains("icon(top-left)"));
    }
}
