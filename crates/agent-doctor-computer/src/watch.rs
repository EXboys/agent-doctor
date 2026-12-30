//! Lightweight change-driven screen ring buffer and diff/ROI helpers.
//!
//! Runs on demand while the user is in a live voice call or running computer
//! actions, and automatically parks after [`IDLE_SLEEP`] of inactivity so idle
//! CPU stays at zero.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::common::Shot;

const RING_CAPACITY: usize = 4;
const POLL_INTERVAL: Duration = Duration::from_millis(300);
const IDLE_SLEEP: Duration = Duration::from_secs(20);
const DIFF_CELL_THRESHOLD: u8 = 16;
const UNCHANGED_RATIO: f64 = 0.004;
const LOCALIZED_MAX_RATIO: f64 = 0.28;
const FINGERPRINT_GRID: usize = 48;

/// Normalized change summary between two 48×48 grayscale fingerprints.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DiffSummary {
    /// Fraction of grid cells that changed (`0.0..=1.0`).
    pub(crate) changed_ratio: f64,
    /// Normalized `(x, y, w, h)` bounding box in `[0.0, 1.0]` covering changed cells.
    pub(crate) bbox_norm: Option<(f64, f64, f64, f64)>,
}

impl DiffSummary {
    pub(crate) fn is_unchanged(&self) -> bool {
        self.changed_ratio < UNCHANGED_RATIO
    }

    pub(crate) fn is_localized(&self) -> bool {
        !self.is_unchanged()
            && self.changed_ratio <= LOCALIZED_MAX_RATIO
            && self.bbox_norm.is_some()
    }
}

/// Compare two 48×48 grayscale fingerprints and return the changed ratio plus
/// normalized bounding box of all changed cells.
pub(crate) fn compute_diff_summary(prev: &[u8], curr: &[u8]) -> Option<DiffSummary> {
    let expected = FINGERPRINT_GRID * FINGERPRINT_GRID;
    if prev.len() != expected || curr.len() != expected {
        return None;
    }
    let mut changed = 0usize;
    let mut min_x = FINGERPRINT_GRID;
    let mut min_y = FINGERPRINT_GRID;
    let mut max_x = 0usize;
    let mut max_y = 0usize;

    for y in 0..FINGERPRINT_GRID {
        let row = y * FINGERPRINT_GRID;
        for x in 0..FINGERPRINT_GRID {
            let idx = row + x;
            if prev[idx].abs_diff(curr[idx]) > DIFF_CELL_THRESHOLD {
                changed += 1;
                if x < min_x {
                    min_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }

    let changed_ratio = changed as f64 / expected as f64;
    let bbox_norm = if changed == 0 {
        None
    } else {
        let grid = FINGERPRINT_GRID as f64;
        let x = min_x as f64 / grid;
        let y = min_y as f64 / grid;
        let w = (max_x - min_x + 1) as f64 / grid;
        let h = (max_y - min_y + 1) as f64 / grid;
        Some((x, y, w, h))
    };
    Some(DiffSummary {
        changed_ratio,
        bbox_norm,
    })
}

/// Convert a normalized diff bounding box into clamped snapshot-local points
/// `(x, y, w, h)` with surrounding context padding.
pub(crate) fn diff_rect_points(
    bbox_norm: (f64, f64, f64, f64),
    points: (i64, i64),
    pad: f64,
) -> (i64, i64, i64, i64) {
    let pw = points.0.max(1) as f64;
    let ph = points.1.max(1) as f64;
    let left = (bbox_norm.0 * pw - pad).clamp(0.0, pw);
    let top = (bbox_norm.1 * ph - pad).clamp(0.0, ph);
    let right = ((bbox_norm.0 + bbox_norm.2) * pw + pad).clamp(left, pw);
    let bottom = ((bbox_norm.1 + bbox_norm.3) * ph + pad).clamp(top, ph);
    (
        left.floor() as i64,
        top.floor() as i64,
        (right - left).ceil().max(1.0) as i64,
        (bottom - top).ceil().max(1.0) as i64,
    )
}

/// Count how many tab-separated control rows fall inside `(rx, ry, rw, rh)`.
pub(crate) fn count_controls_in_rect(body: &str, rect: (i64, i64, i64, i64)) -> usize {
    let (rx, ry, rw, rh) = rect;
    let mut count = 0usize;
    for line in body.lines() {
        let mut parts = line.split('\t');
        let role = parts.next().unwrap_or("").trim();
        if !matches!(role, "button" | "text field" | "text" | "row" | "ocr") {
            continue;
        }
        let _label = parts.next();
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
        if x.is_finite()
            && y.is_finite()
            && x >= rx as f64
            && x <= (rx + rw) as f64
            && y >= ry as f64
            && y <= (ry + rh) as f64
        {
            count += 1;
        }
    }
    count
}

/// Crop `shot.path` to the localized changed ROI `(rx, ry, rw, rh)` in points
/// and save it as a new temp PNG. Returns the cropped [`Shot`] on success.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) fn crop_shot_to_roi(shot: &Shot, rect: (i64, i64, i64, i64)) -> Option<Shot> {
    let (rx, ry, rw, rh) = rect;
    if rw < 80 || rh < 60 || shot.points.0 <= 0 || shot.points.1 <= 0 {
        return None;
    }
    let scale_x = shot.pixels.0 as f64 / shot.points.0 as f64;
    let scale_y = shot.pixels.1 as f64 / shot.points.1 as f64;
    let img = image::open(Path::new(&shot.path)).ok()?;
    let px = ((rx as f64) * scale_x).floor().max(0.0) as u32;
    let py = ((ry as f64) * scale_y).floor().max(0.0) as u32;
    let pw = ((rw as f64) * scale_x).ceil().max(1.0) as u32;
    let ph = ((rh as f64) * scale_y).ceil().max(1.0) as u32;
    let max_w = img.width().saturating_sub(px);
    let max_h = img.height().saturating_sub(py);
    let cw = pw.min(max_w);
    let ch = ph.min(max_h);
    if cw < 32 || ch < 32 {
        return None;
    }
    let cropped = img.crop_imm(px, py, cw, ch);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = format!("/tmp/agent-doctor-roi-{stamp}.png");
    cropped.save(&path).ok()?;
    Some(Shot {
        path,
        pixels: (cw as i64, ch as i64),
        points: (rw, rh),
        scale: if rw > 0 {
            cw as f64 / rw as f64
        } else {
            shot.scale
        },
    })
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn crop_shot_to_roi(_shot: &Shot, _rect: (i64, i64, i64, i64)) -> Option<Shot> {
    None
}

/// One captured frame held inside the background ring buffer.
#[derive(Clone)]
pub(crate) struct WatchFrame {
    pub(crate) seq: u64,
    pub(crate) app_key: String,
    pub(crate) path: String,
    pub(crate) pixels: (i64, i64),
    pub(crate) points: (i64, i64),
    pub(crate) scale: f64,
    pub(crate) origin: (f64, f64),
    pub(crate) fingerprint: Vec<u8>,
    pub(crate) captured_at: Instant,
}

impl WatchFrame {
    pub(crate) fn to_shot(&self) -> Shot {
        Shot {
            path: self.path.clone(),
            pixels: self.pixels,
            points: self.points,
            scale: self.scale,
        }
    }
}

/// Result produced by the platform's fast in-process capture callback.
pub(crate) struct RawWatchCapture {
    pub(crate) shot: Shot,
    pub(crate) origin: (f64, f64),
    pub(crate) fingerprint: Vec<u8>,
}

type CaptureFn = fn(&str) -> Option<RawWatchCapture>;

struct WatchState {
    target_app: String,
    active_until: Option<Instant>,
    seq: u64,
    frames: VecDeque<WatchFrame>,
    started: bool,
    capture_fn: Option<CaptureFn>,
}

struct WatchHub {
    state: Mutex<WatchState>,
    changed: Condvar,
}

static HUB: OnceLock<WatchHub> = OnceLock::new();

fn hub() -> &'static WatchHub {
    HUB.get_or_init(|| WatchHub {
        state: Mutex::new(WatchState {
            target_app: String::new(),
            active_until: None,
            seq: 0,
            frames: VecDeque::with_capacity(RING_CAPACITY + 1),
            started: false,
            capture_fn: None,
        }),
        changed: Condvar::new(),
    })
}

fn norm_app(app: &str) -> String {
    app.trim().to_ascii_lowercase()
}

/// Register the platform's fast in-process capture function once at startup.
pub(crate) fn register_capture(f: CaptureFn) {
    let h = hub();
    let mut guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
    guard.capture_fn = Some(f);
}

/// Wake (or keep warm) the background change-driven watcher for `app`.
pub(crate) fn touch(app: &str) {
    let h = hub();
    let mut guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.capture_fn.is_none() {
        return;
    }
    guard.target_app = app.trim().to_string();
    guard.active_until = Some(Instant::now() + IDLE_SLEEP);
    if !guard.started {
        guard.started = true;
        let _ = thread::Builder::new()
            .name("computer-screen-watch".into())
            .spawn(worker_loop);
    }
    h.changed.notify_all();
}

/// Current monotonic change sequence number.
pub(crate) fn current_seq() -> u64 {
    let guard = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    guard.seq
}

/// Return the newest buffered frame for `app` if it is no older than `max_age`
/// and its PNG still exists on disk.
pub(crate) fn fresh_frame(app: &str, max_age: Duration) -> Option<WatchFrame> {
    let want = norm_app(app);
    let guard = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    let latest = guard.frames.back()?;
    if latest.app_key != want {
        return None;
    }
    if latest.captured_at.elapsed() > max_age {
        return None;
    }
    if !Path::new(&latest.path).is_file() {
        return None;
    }
    Some(latest.clone())
}

/// Wait until a changed frame with `seq > since_seq` arrives for `app`, or
/// until `max_wait` elapses. Returns the changed frame if one arrived.
pub(crate) fn wait_for_change(app: &str, since_seq: u64, max_wait: Duration) -> Option<WatchFrame> {
    touch(app);
    let want = norm_app(app);
    let deadline = Instant::now() + max_wait;
    let h = hub();
    let mut guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(latest) = guard.frames.back() {
            if latest.seq > since_seq && latest.app_key == want && Path::new(&latest.path).is_file()
            {
                return Some(latest.clone());
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        let remaining = deadline.saturating_duration_since(now);
        let (next, _) = h
            .changed
            .wait_timeout(guard, remaining.min(Duration::from_millis(120)))
            .unwrap_or_else(|e| e.into_inner());
        guard = next;
    }
}

fn worker_loop() {
    let h = hub();
    loop {
        let (capture_fn, target_app) = {
            let mut guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                let awake = guard
                    .active_until
                    .map(|until| Instant::now() < until)
                    .unwrap_or(false);
                if awake {
                    if let Some(f) = guard.capture_fn {
                        break (f, guard.target_app.clone());
                    }
                }
                guard = h.changed.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
        };

        if let Some(raw) = capture_fn(&target_app) {
            let app_key = norm_app(&target_app);
            let mut guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
            let unchanged = guard
                .frames
                .back()
                .filter(|last| last.app_key == app_key)
                .and_then(|last| compute_diff_summary(&last.fingerprint, &raw.fingerprint))
                .map(|summary| summary.is_unchanged())
                .unwrap_or(false);

            if unchanged {
                if let Some(last) = guard.frames.back_mut() {
                    last.captured_at = Instant::now();
                }
                let _ = std::fs::remove_file(&raw.shot.path);
            } else {
                guard.seq = guard.seq.saturating_add(1);
                let frame = WatchFrame {
                    seq: guard.seq,
                    app_key,
                    path: raw.shot.path,
                    pixels: raw.shot.pixels,
                    points: raw.shot.points,
                    scale: raw.shot.scale,
                    origin: raw.origin,
                    fingerprint: raw.fingerprint,
                    captured_at: Instant::now(),
                };
                guard.frames.push_back(frame);
                while guard.frames.len() > RING_CAPACITY {
                    if let Some(evicted) = guard.frames.pop_front() {
                        let _ = std::fs::remove_file(&evicted.path);
                    }
                }
                h.changed.notify_all();
            }
        }

        let guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = h.changed.wait_timeout(guard, POLL_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_summary_detects_unchanged_and_localized_region() {
        let base = vec![100u8; FINGERPRINT_GRID * FINGERPRINT_GRID];
        let same = compute_diff_summary(&base, &base).unwrap();
        assert!(same.is_unchanged());
        assert_eq!(same.bbox_norm, None);

        // Mutate a small 6×4 popup patch near the top-right quadrant.
        let mut next = base.clone();
        for y in 12..16 {
            for x in 24..30 {
                next[y * FINGERPRINT_GRID + x] = 220;
            }
        }
        let summary = compute_diff_summary(&base, &next).unwrap();
        assert!(summary.is_localized());
        assert!(summary.changed_ratio > 0.005 && summary.changed_ratio < 0.05);
        let bbox = summary.bbox_norm.unwrap();
        assert!((bbox.0 - 0.5).abs() < 0.01);
        assert!((bbox.1 - 0.25).abs() < 0.01);

        let rect = diff_rect_points(bbox, (1000, 800), 40.0);
        assert_eq!(rect, (460, 160, 205, 147));
    }

    #[test]
    fn count_controls_in_rect_filters_to_changed_box() {
        let body = "button\t取消\t100\t100\nbutton\t确定\t520\t220\nocr\t知道了\t560\t240\n";
        assert_eq!(count_controls_in_rect(body, (460, 160, 200, 150)), 2);
    }
}
