//! macOS `.app` bundle detection, fingerprinting, and release-root seeding.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_doctor_release::{generation_dir, read_current, write_current_atomic};
use sha2::{Digest, Sha256};

use crate::desktop_exe::{desktop_exe_in_generation, desktop_exe_name};
use crate::generation_companions::codesign_macos_binary_if_configured;

pub const LAUNCHER_PAYLOAD_DIR: &str = "launcher-payload";
const FINGERPRINT_FILE: &str = "app-bundle-fingerprint";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppBundleLayout {
    pub app_root: PathBuf,
    pub contents: PathBuf,
    pub macos: PathBuf,
    pub resources: PathBuf,
}

pub fn app_bundle_layout_from_exe_path(exe: &Path) -> Option<AppBundleLayout> {
    let macos = exe.parent()?;
    if macos.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let app_root = contents.parent()?;
    if app_root.extension().and_then(|e| e.to_str()) != Some("app") {
        return None;
    }
    Some(AppBundleLayout {
        app_root: app_root.to_path_buf(),
        contents: contents.to_path_buf(),
        macos: macos.to_path_buf(),
        resources: contents.join("Resources"),
    })
}

pub fn running_app_bundle_layout() -> Option<AppBundleLayout> {
    let exe = std::env::current_exe().ok()?;
    app_bundle_layout_from_exe_path(&exe)
}

pub fn payload_desktop_path(layout: &AppBundleLayout) -> PathBuf {
    layout
        .resources
        .join(LAUNCHER_PAYLOAD_DIR)
        .join(desktop_exe_name())
}

pub fn read_cf_bundle_executable(info_plist: &Path) -> io::Result<String> {
    let raw = fs::read_to_string(info_plist)?;
    parse_cf_bundle_executable_xml(&raw).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("CFBundleExecutable not found in {}", info_plist.display()),
        )
    })
}

fn parse_cf_bundle_executable_xml(plist: &str) -> Option<String> {
    let key = "<key>CFBundleExecutable</key>";
    let after_key = plist.split(key).nth(1)?;
    let after_string = after_key.split("<string>").nth(1)?;
    let value = after_string.split("</string>").next()?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn fallback_macos_entry_name(layout: &AppBundleLayout) -> Option<String> {
    fs::read_dir(&layout.macos)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.is_file())?
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
}

pub fn bundled_desktop_source(layout: &AppBundleLayout) -> Option<PathBuf> {
    let payload = payload_desktop_path(layout);
    if payload.is_file() {
        return Some(payload);
    }
    let plist = layout.contents.join("Info.plist");
    let entry_name = read_cf_bundle_executable(&plist)
        .ok()
        .or_else(|| fallback_macos_entry_name(layout))?;
    let entry = layout.macos.join(entry_name);
    if entry.is_file() {
        Some(entry)
    } else {
        None
    }
}

pub fn compute_bundled_fingerprint(desktop: &Path) -> io::Result<String> {
    let bytes = fs::read(desktop)?;
    let digest = Sha256::digest(bytes);
    Ok(format!("{:x}", digest))
}

fn fingerprint_path(root: &Path) -> PathBuf {
    root.join(FINGERPRINT_FILE)
}

pub fn read_stored_fingerprint(root: &Path) -> io::Result<Option<String>> {
    let path = fingerprint_path(root);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

pub fn write_stored_fingerprint(root: &Path, fingerprint: &str) -> io::Result<()> {
    fs::create_dir_all(root)?;
    fs::write(fingerprint_path(root), fingerprint.as_bytes())
}

/// Basenames inside a macOS `.app` (`Contents/MacOS` / `Contents/Resources`).
/// These never use `.exe` even when unit tests run on Windows CI.
fn bundle_companion_filenames() -> &'static [&'static str] {
    &[
        "agent-doctor-cli",
        "agent-doctor-mcp",
        "agent-doctor-exec-host",
    ]
}

/// Filenames under `releases/<gen-id>/` (platform suffix on Windows).
fn generation_companion_filename(bundle_name: &str) -> &str {
    #[cfg(windows)]
    {
        match bundle_name {
            "agent-doctor-cli" => "agent-doctor-cli.exe",
            "agent-doctor-mcp" => "agent-doctor-mcp.exe",
            "agent-doctor-exec-host" => "agent-doctor-exec-host.exe",
            other => other,
        }
    }
    #[cfg(not(windows))]
    {
        bundle_name
    }
}

pub fn copy_companions_from_bundle(layout: &AppBundleLayout, gen_dir: &Path) -> io::Result<()> {
    let payload_dir = layout.resources.join(LAUNCHER_PAYLOAD_DIR);
    for bundle_name in bundle_companion_filenames() {
        let Some(src) = find_companion_in_bundle(layout, &payload_dir, bundle_name) else {
            continue;
        };
        let dest = gen_dir.join(generation_companion_filename(bundle_name));
        fs::copy(&src, &dest)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
        }
        codesign_macos_binary_if_configured(&dest)?;
    }
    Ok(())
}

fn find_companion_in_bundle(
    layout: &AppBundleLayout,
    payload_dir: &Path,
    name: &str,
) -> Option<PathBuf> {
    [
        layout.macos.join(name),
        layout.resources.join(name),
        payload_dir.join(name),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
}

fn new_bundle_generation_id() -> String {
    format!(
        "gen-bundle-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    )
}

pub fn stage_bundled_app_generation(
    root: &Path,
    layout: &AppBundleLayout,
    desktop_src: &Path,
) -> io::Result<String> {
    let gen_id = new_bundle_generation_id();
    let gen_dir = generation_dir(root, &gen_id);
    fs::create_dir_all(&gen_dir)?;
    let dest = desktop_exe_in_generation(&gen_dir);
    fs::copy(desktop_src, &dest)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
    }
    codesign_macos_binary_if_configured(&dest)?;
    copy_companions_from_bundle(layout, &gen_dir)?;
    Ok(gen_id)
}

/// Seed or stage an upgrade from the running `.app` bundle before supervisor startup.
pub fn ensure_app_bundle_bootstrap() -> io::Result<()> {
    let Some(layout) = running_app_bundle_layout() else {
        return Ok(());
    };
    ensure_app_bundle_bootstrap_for_layout(&layout, None)
}

pub fn ensure_app_bundle_bootstrap_for_layout(
    layout: &AppBundleLayout,
    release_root_override: Option<&Path>,
) -> io::Result<()> {
    let Some(desktop_src) = bundled_desktop_source(layout) else {
        return Ok(());
    };
    let root = release_root_override
        .map(Path::to_path_buf)
        .or_else(agent_doctor_release::effective_release_root)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "release root unavailable"))?;
    fs::create_dir_all(&root)?;

    let fingerprint = compute_bundled_fingerprint(&desktop_src)?;
    if read_stored_fingerprint(&root)?.as_deref() == Some(fingerprint.as_str()) {
        return Ok(());
    }

    let gen_id = stage_bundled_app_generation(&root, layout, &desktop_src)?;
    let mut state = read_current(&root)?;
    if state.active.is_none() {
        state.active = Some(gen_id.clone());
        state.lkg = Some(gen_id);
        state.pending = None;
    } else {
        state.pending = Some(gen_id);
    }
    write_current_atomic(&root, &state)?;
    write_stored_fingerprint(&root, &fingerprint)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_release::{read_current, write_current_atomic, CurrentState};

    const FIXTURE_CLI: &str = "agent-doctor-cli";

    fn staged_cli_path(root: &Path, gen: &str) -> PathBuf {
        generation_dir(root, gen).join(generation_companion_filename(FIXTURE_CLI))
    }

    fn write_plist(contents: &Path, exec_name: &str) {
        fs::create_dir_all(contents).unwrap();
        fs::write(
            contents.join("Info.plist"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>{exec_name}</string>
</dict></plist>"#
            ),
        )
        .unwrap();
    }

    fn fake_app_bundle(tmp: &Path, exec_name: &str, desktop_body: &[u8]) -> AppBundleLayout {
        let app_root = tmp.join("Agent Doctor.app");
        let contents = app_root.join("Contents");
        let macos = contents.join("MacOS");
        let resources = contents.join("Resources");
        fs::create_dir_all(&macos).unwrap();
        fs::create_dir_all(&resources).unwrap();
        write_plist(&contents, exec_name);
        fs::write(macos.join(exec_name), desktop_body).unwrap();
        AppBundleLayout {
            app_root,
            contents,
            macos,
            resources,
        }
    }

    #[test]
    fn parses_cf_bundle_executable() {
        let plist = r#"<key>CFBundleExecutable</key><string>agent-doctor-desktop</string>"#;
        assert_eq!(
            parse_cf_bundle_executable_xml(plist).as_deref(),
            Some("agent-doctor-desktop")
        );
    }

    #[test]
    fn detects_layout_from_exe_inside_app() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = fake_app_bundle(tmp.path(), "agent-doctor-desktop", b"desk");
        let exe = layout.macos.join("agent-doctor-launcher");
        fs::write(&exe, b"launcher").unwrap();
        let detected = app_bundle_layout_from_exe_path(&exe).unwrap();
        assert_eq!(detected.app_root, layout.app_root);
    }

    #[test]
    fn first_launch_seeds_active_and_lkg() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = fake_app_bundle(tmp.path(), "agent-doctor-launcher", b"");
        let payload = payload_desktop_path(&layout);
        fs::create_dir_all(payload.parent().unwrap()).unwrap();
        fs::write(&payload, b"desktop-v1").unwrap();
        fs::write(layout.resources.join(FIXTURE_CLI), b"cli").unwrap();

        ensure_app_bundle_bootstrap_for_layout(&layout, Some(tmp.path())).unwrap();
        let state = read_current(tmp.path()).unwrap();
        assert!(state.active.is_some());
        assert_eq!(state.active, state.lkg);
        assert!(state.pending.is_none());
        assert!(read_stored_fingerprint(tmp.path()).unwrap().is_some());

        ensure_app_bundle_bootstrap_for_layout(&layout, Some(tmp.path())).unwrap();
        let state2 = read_current(tmp.path()).unwrap();
        assert_eq!(state.active, state2.active);
        assert!(state2.pending.is_none());
    }

    #[test]
    fn upgrade_stages_pending_when_fingerprint_changes() {
        let tmp = tempfile::tempdir().unwrap();
        write_current_atomic(
            tmp.path(),
            &CurrentState {
                active: Some("gen-old".into()),
                lkg: Some("gen-old".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let layout = fake_app_bundle(tmp.path(), "agent-doctor-launcher", b"");
        let payload = payload_desktop_path(&layout);
        fs::create_dir_all(payload.parent().unwrap()).unwrap();
        fs::write(&payload, b"desktop-v2").unwrap();

        ensure_app_bundle_bootstrap_for_layout(&layout, Some(tmp.path())).unwrap();
        let state = read_current(tmp.path()).unwrap();
        assert_eq!(state.active.as_deref(), Some("gen-old"));
        assert!(state
            .pending
            .as_ref()
            .is_some_and(|p| p.starts_with("gen-bundle-")));
        assert!(generation_dir(tmp.path(), state.pending.as_ref().unwrap())
            .join(desktop_exe_name())
            .is_file());
    }

    #[test]
    fn copies_companion_from_resources() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = fake_app_bundle(tmp.path(), "agent-doctor-launcher", b"");
        let payload = payload_desktop_path(&layout);
        fs::create_dir_all(payload.parent().unwrap()).unwrap();
        fs::write(&payload, b"d").unwrap();
        fs::write(layout.resources.join(FIXTURE_CLI), b"cli-bytes").unwrap();

        ensure_app_bundle_bootstrap_for_layout(&layout, Some(tmp.path())).unwrap();
        let state = read_current(tmp.path()).unwrap();
        let gen = state.active.unwrap();
        assert_eq!(
            fs::read(staged_cli_path(tmp.path(), &gen)).unwrap(),
            b"cli-bytes"
        );
    }
}
