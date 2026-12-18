use super::*;

pub(super) fn hide_pref_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("island-hide"))
}

pub(super) fn read_hide_pref(app: &AppHandle) -> Option<bool> {
    let raw = std::fs::read_to_string(hide_pref_path(app)?).ok()?;
    match raw.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

pub(super) fn write_hide_pref(app: &AppHandle, hide: bool) {
    let Some(path) = hide_pref_path(app) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, if hide { "1" } else { "0" });
}

pub(super) fn enabled_pref_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("island-enabled"))
}

pub(super) fn read_enabled_pref(app: &AppHandle) -> Option<bool> {
    let raw = std::fs::read_to_string(enabled_pref_path(app)?).ok()?;
    match raw.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

pub(super) fn write_enabled_pref(app: &AppHandle, enabled: bool) {
    let Some(path) = enabled_pref_path(app) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, if enabled { "1" } else { "0" });
}

/// Off means the bar stays away, even while a turn is running.
pub(crate) fn chrome_if_enabled(enabled: bool, chrome: Chrome) -> Chrome {
    if enabled {
        chrome
    } else {
        Chrome::Hidden
    }
}

pub(super) fn chip_place_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("island-chip-place"))
}

pub(super) fn read_chip_place(app: &AppHandle) -> Option<HashMap<(i32, i32), (f64, f64)>> {
    let raw = std::fs::read_to_string(chip_place_path(app)?).ok()?;
    Some(parse_chip_place(&raw))
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn write_chip_place(app: &AppHandle, map: &HashMap<(i32, i32), (f64, f64)>) {
    let Some(path) = chip_place_path(app) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, format_chip_place(map));
}

pub(super) fn ensure_hide_pref_loaded(app: &AppHandle) {
    let host = app.state::<IslandHost>();
    let mut guard = host.lock();
    if guard.pref_loaded {
        return;
    }
    guard.pref_loaded = true;
    if let Some(hide) = read_hide_pref(app) {
        guard.snapshot.hide_when_idle = hide;
    }
    if let Some(enabled) = read_enabled_pref(app) {
        guard.enabled = enabled;
    }
}

pub(super) fn ensure_chip_place_loaded(app: &AppHandle) {
    let host = app.state::<IslandHost>();
    let mut guard = host.lock();
    if guard.chip_place_loaded {
        return;
    }
    guard.chip_place_loaded = true;
    if let Some(place) = read_chip_place(app) {
        guard.chip_place = place;
    }
}
