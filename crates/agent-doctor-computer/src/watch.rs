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

use crate::common::{PlacedShot, Shot};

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
    let path = crate::common::shot_file_path("roi");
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

/// One captured frame held inside the background ring buffer. The ring owns
/// this file; callers only ever receive a private copy.
struct WatchFrame {
    seq: u64,
    app_key: String,
    path: String,
    pixels: (i64, i64),
    points: (i64, i64),
    scale: f64,
    origin: (f64, f64),
    size: (f64, f64),
    fingerprint: Vec<u8>,
    captured_at: Instant,
}

impl WatchFrame {
    fn same_place(&self, other: &PlacedShot) -> bool {
        self.origin == other.origin && self.size == other.size && self.pixels == other.shot.pixels
    }

    /// Copy the frame to a file the caller owns, so cropping it in place or
    /// evicting this frame later cannot affect the other side. Call while
    /// holding the hub lock so eviction cannot remove the source midway.
    fn copy_out(&self) -> Option<PlacedShot> {
        let dir = Path::new(&self.path).parent()?;
        let dest = dir.join(format!(
            "agent-doctor-screen-{}.png",
            crate::common::unique_shot_stamp()
        ));
        let mut source = std::fs::File::open(&self.path).ok()?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut target = options.open(&dest).ok()?;
        if std::io::copy(&mut source, &mut target).is_err() {
            drop(target);
            let _ = std::fs::remove_file(&dest);
            return None;
        }
        Some(PlacedShot {
            shot: Shot {
                path: dest.to_string_lossy().into_owned(),
                pixels: self.pixels,
                points: self.points,
                scale: self.scale,
            },
            origin: self.origin,
            size: self.size,
        })
    }

    fn copy_out_meta(&self) -> Option<HandedFrame> {
        let placed = self.copy_out()?;
        Some(HandedFrame {
            placed,
            seq: self.seq,
            age_ms: self.captured_at.elapsed().as_millis().min(u64::MAX as u128) as u64,
            fingerprint: self.fingerprint.clone(),
        })
    }
}

/// A private frame copy handed out from the watcher ring, together with its
/// sequence number, freshness, and precomputed 48×48 fingerprint.
pub(crate) struct HandedFrame {
    pub(crate) placed: PlacedShot,
    pub(crate) seq: u64,
    pub(crate) age_ms: u64,
    pub(crate) fingerprint: Vec<u8>,
}

/// Result produced by the platform's fast in-process capture callback.
pub(crate) struct RawWatchCapture {
    pub(crate) placed: PlacedShot,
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
    last_action: Option<(String, u64, Instant)>,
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
            last_action: None,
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

/// Bookmark the pre-action sequence number and wake the background watcher so
/// a frame captured *during* the action is handed back immediately on the next
/// `screen_look(after_action=true)` instead of missing the seq and waiting 450ms.
pub(crate) fn note_action_start(app: &str) {
    touch(app);
    let h = hub();
    let mut guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
    let seq = guard.seq;
    guard.last_action = Some((norm_app(app), seq, Instant::now()));
}

/// Consume the pre-action sequence number recorded by [`note_action_start`] if
/// it is fresh (< 5s) and matches `app` (or either side is empty).
pub(crate) fn take_action_since_seq(app: &str) -> Option<u64> {
    let want = norm_app(app);
    let mut guard = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    let (recorded_app, seq, at) = guard.last_action.take()?;
    if at.elapsed() > Duration::from_secs(5) {
        return None;
    }
    if recorded_app.is_empty() || want.is_empty() || recorded_app == want {
        Some(seq)
    } else {
        None
    }
}

/// Current monotonic change sequence number.
pub(crate) fn current_seq() -> u64 {
    let guard = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    guard.seq
}

/// Return a private copy of the newest buffered frame for `app` (with metadata)
/// if it is no older than `max_age` and its PNG still exists on disk.
pub(crate) fn fresh_frame_meta(app: &str, max_age: Duration) -> Option<HandedFrame> {
    let want = norm_app(app);
    let guard = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    let latest = guard.frames.back()?;
    if latest.app_key != want || latest.captured_at.elapsed() > max_age {
        return None;
    }
    latest.copy_out_meta()
}

/// Return a private copy of the newest buffered frame for `app` if it is no
/// older than `max_age` and its PNG still exists on disk.
#[allow(dead_code)]
pub(crate) fn fresh_frame(app: &str, max_age: Duration) -> Option<PlacedShot> {
    fresh_frame_meta(app, max_age).map(|f| f.placed)
}

/// Return the newest changed frame (`seq > since_seq`) as a downscaled JPEG
/// ready to stream into a live voice model. Returns `None` when nothing changed
/// since `since_seq` or no recent frame is available.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) fn latest_jpeg(since_seq: u64, max_dim: u32) -> Option<(u64, Vec<u8>, u32, u32)> {
    let (seq, png_bytes) = {
        let guard = hub().state.lock().unwrap_or_else(|e| e.into_inner());
        let latest = guard.frames.back()?;
        if latest.seq <= since_seq || latest.captured_at.elapsed() > Duration::from_secs(6) {
            return None;
        }
        let bytes = std::fs::read(&latest.path).ok()?;
        (latest.seq, bytes)
    };
    let img = image::load_from_memory(&png_bytes).ok()?;
    let max_dim = max_dim.clamp(256, 1280);
    let resized = if img.width().max(img.height()) > max_dim {
        img.resize(max_dim, max_dim, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgb = resized.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    let mut out = Vec::with_capacity(32 * 1024);
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 65);
    encoder
        .encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some((seq, out, w, h))
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn latest_jpeg(_since_seq: u64, _max_dim: u32) -> Option<(u64, Vec<u8>, u32, u32)> {
    None
}

/// Wait until a changed frame with `seq > since_seq` arrives for `app`, or
/// until `max_wait` elapses. Returns a private copy with frame metadata.
pub(crate) fn wait_for_change_meta(
    app: &str,
    since_seq: u64,
    max_wait: Duration,
) -> Option<HandedFrame> {
    on_change(app, since_seq, max_wait, WatchFrame::copy_out_meta).flatten()
}

/// Wait until a changed frame with `seq > since_seq` arrives for `app`, or
/// until `max_wait` elapses. Returns a private copy of that frame.
#[allow(dead_code)]
pub(crate) fn wait_for_change(app: &str, since_seq: u64, max_wait: Duration) -> Option<PlacedShot> {
    wait_for_change_meta(app, since_seq, max_wait).map(|f| f.placed)
}

/// Same wait as [`wait_for_change`] for callers that capture on their own.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn await_change(app: &str, since_seq: u64, max_wait: Duration) -> bool {
    on_change(app, since_seq, max_wait, |_| ()).is_some()
}

fn on_change<T>(
    app: &str,
    since_seq: u64,
    max_wait: Duration,
    take: impl FnOnce(&WatchFrame) -> T,
) -> Option<T> {
    touch(app);
    let want = norm_app(app);
    let deadline = Instant::now() + max_wait;
    let h = hub();
    let mut guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(latest) = guard.frames.back() {
            if latest.seq > since_seq && latest.app_key == want && Path::new(&latest.path).is_file()
            {
                return Some(take(latest));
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

/// Add a capture to the ring. True when it counts as a new frame.
fn store_frame(state: &mut WatchState, app_key: String, raw: RawWatchCapture) -> bool {
    let RawWatchCapture {
        placed,
        fingerprint,
    } = raw;
    // A window that only moved keeps its pixels but needs the new origin.
    let unchanged = state
        .frames
        .back()
        .filter(|last| last.app_key == app_key && last.same_place(&placed))
        .filter(|last| Path::new(&last.path).is_file())
        .and_then(|last| compute_diff_summary(&last.fingerprint, &fingerprint))
        .is_some_and(|summary| summary.is_unchanged());
    if unchanged {
        if let Some(last) = state.frames.back_mut() {
            last.captured_at = Instant::now();
        }
        let _ = std::fs::remove_file(&placed.shot.path);
        return false;
    }
    state.seq = state.seq.saturating_add(1);
    state.frames.push_back(WatchFrame {
        seq: state.seq,
        app_key,
        path: placed.shot.path,
        pixels: placed.shot.pixels,
        points: placed.shot.points,
        scale: placed.shot.scale,
        origin: placed.origin,
        size: placed.size,
        fingerprint,
        captured_at: Instant::now(),
    });
    while state.frames.len() > RING_CAPACITY {
        if let Some(evicted) = state.frames.pop_front() {
            let _ = std::fs::remove_file(&evicted.path);
        }
    }
    true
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
            let mut guard = h.state.lock().unwrap_or_else(|e| e.into_inner());
            if store_frame(&mut guard, norm_app(&target_app), raw) {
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

    fn empty_state() -> WatchState {
        WatchState {
            target_app: String::new(),
            active_until: None,
            seq: 0,
            frames: VecDeque::new(),
            started: false,
            capture_fn: None,
            last_action: None,
        }
    }

    fn capture(shade: u8, origin: (f64, f64)) -> RawWatchCapture {
        let path = std::env::temp_dir().join(format!(
            "agent-doctor-screen-{}.png",
            crate::common::unique_shot_stamp()
        ));
        std::fs::write(&path, [shade; 8]).unwrap();
        RawWatchCapture {
            placed: PlacedShot {
                shot: Shot {
                    path: path.to_string_lossy().into_owned(),
                    pixels: (800, 600),
                    points: (800, 600),
                    scale: 1.0,
                },
                origin,
                size: (800.0, 600.0),
            },
            fingerprint: vec![shade; FINGERPRINT_GRID * FINGERPRINT_GRID],
        }
    }

    fn clear(state: WatchState) {
        for frame in state.frames {
            let _ = std::fs::remove_file(frame.path);
        }
    }

    #[test]
    fn a_handed_out_frame_is_independent_of_the_ring() {
        let mut state = empty_state();
        assert!(store_frame(
            &mut state,
            "app".into(),
            capture(10, (5.0, 6.0))
        ));
        let cached = state.frames.back().unwrap();
        let cached_path = cached.path.clone();
        let mine = cached.copy_out().unwrap();
        assert_ne!(mine.shot.path, cached_path);
        assert_eq!(mine.origin, (5.0, 6.0));
        assert_eq!(mine.size, (800.0, 600.0));

        std::fs::write(&mine.shot.path, b"cropped").unwrap();
        assert_eq!(std::fs::read(&cached_path).unwrap(), vec![10u8; 8]);

        for i in 0..RING_CAPACITY {
            let shade = if i % 2 == 0 { 200 } else { 20 };
            assert!(store_frame(
                &mut state,
                "app".into(),
                capture(shade, (5.0, 6.0))
            ));
        }
        assert!(!Path::new(&cached_path).exists());
        assert_eq!(std::fs::read(&mine.shot.path).unwrap(), b"cropped");
        let _ = std::fs::remove_file(&mine.shot.path);
        clear(state);
    }

    #[test]
    fn a_moved_window_replaces_the_cached_frame() {
        let mut state = empty_state();
        assert!(store_frame(
            &mut state,
            "app".into(),
            capture(10, (0.0, 0.0))
        ));
        assert!(!store_frame(
            &mut state,
            "app".into(),
            capture(10, (0.0, 0.0))
        ));
        assert!(store_frame(
            &mut state,
            "app".into(),
            capture(10, (50.0, 0.0))
        ));
        assert_eq!(state.frames.back().unwrap().origin, (50.0, 0.0));
        clear(state);
    }

    #[test]
    fn count_controls_in_rect_filters_to_changed_box() {
        let body = "button\t取消\t100\t100\nbutton\t确定\t520\t220\nocr\t知道了\t560\t240\n";
        assert_eq!(count_controls_in_rect(body, (460, 160, 200, 150)), 2);
    }

    #[test]
    fn action_baseline_records_and_consumes_once() {
        note_action_start("Calculator");
        let seq = take_action_since_seq("calculator");
        assert!(seq.is_some());
        // Consumed once so stale seq is never reused by a later look
        assert!(take_action_since_seq("calculator").is_none());
        // Mismatched app name does not steal another app's baseline
        note_action_start("TextEdit");
        assert!(take_action_since_seq("Calculator").is_none());
    }
}
