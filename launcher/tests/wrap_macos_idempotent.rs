//! Idempotency of `wrap-macos-app-launcher.sh` when the installed launcher bytes change (e.g. codesign).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("launcher crate has a parent")
        .to_path_buf()
}

fn write_exe(path: &Path, body: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn minimal_info_plist(exe_name: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>{exe_name}</string>
</dict></plist>"#
    )
}

#[test]
fn wrap_macos_app_launcher_twice_preserves_payload_desktop() {
    let root = workspace_root();
    let script = root.join("desktop/scripts/wrap-macos-app-launcher.sh");
    assert!(
        script.is_file(),
        "missing wrap script at {}",
        script.display()
    );

    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("Agent Doctor.app");
    let macos = app.join("Contents/MacOS");
    let resources = app.join("Contents/Resources");
    let payload_dir = resources.join("launcher-payload");
    let desktop_macos = macos.join("agent-doctor-desktop");
    let payload_desktop = payload_dir.join("agent-doctor-desktop");
    let launcher_src = macos.join("launcher-src.bin");
    let publish_src = macos.join("publish-src.bin");

    write_exe(&desktop_macos, b"real-desktop-binary-v1");
    write_exe(&launcher_src, b"launcher-binary-v1");
    write_exe(&publish_src, b"publish-binary-v1");
    fs::create_dir_all(app.join("Contents")).unwrap();
    fs::write(
        app.join("Contents/Info.plist"),
        minimal_info_plist("agent-doctor-desktop"),
    )
    .unwrap();

    let run_wrap = |launcher: &Path| {
        let status = Command::new("bash")
            .arg(&script)
            .arg(&app)
            .arg(launcher)
            .arg(&publish_src)
            .status()
            .expect("bash wrap script");
        assert!(status.success(), "wrap script failed");
    };

    run_wrap(&launcher_src);
    let payload_after_first = fs::read(&payload_desktop).unwrap();
    assert_eq!(payload_after_first, b"real-desktop-binary-v1");

    // Simulate codesign mutating the installed launcher entry between wraps.
    write_exe(&desktop_macos, b"launcher-binary-v1-signed-by-codesign");

    run_wrap(&launcher_src);
    let payload_after_second = fs::read(&payload_desktop).unwrap();
    assert_eq!(
        payload_after_second, payload_after_first,
        "payload desktop must not be replaced by the signed launcher entry"
    );
}
