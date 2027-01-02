use std::fs;

use super::*;
use crate::ui_custom::default_ui_custom_dir;

#[test]
fn manifest_rejects_invalid_json() {
    let dir = tempfile::tempdir().unwrap();
    let custom = dir.path().join("custom");
    fs::create_dir_all(&custom).unwrap();
    let path = custom.join("manifest.json");
    fs::write(&path, "{not json").unwrap();
    let outcome = validate_l1_path(&path);
    assert!(matches!(outcome, L1ValidateOutcome::Failed(_)));
}

#[test]
fn manifest_accepts_minimal_object() {
    let dir = tempfile::tempdir().unwrap();
    let custom = dir.path().join("custom");
    fs::create_dir_all(&custom).unwrap();
    let manifest = custom.join("manifest.json");
    fs::write(
        &manifest,
        r#"{"schema_version":1,"base_app_version":"0","appearance":{},"layout":{},"settings":{},"copy_zh":{},"copy_en":{}}"#,
    )
    .unwrap();
    let outcome = validate_l1_path(&manifest);
    assert!(matches!(outcome, L1ValidateOutcome::Ok { .. }));
}

#[test]
fn command_file_validates_id_and_body() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(&dir).unwrap();
    let path = dir.path().join("demo.md");
    fs::write(&path, "---\ntitle: Hi\n---\nDo the thing\n").unwrap();
    assert!(validate_commands_file(&path, "demo").is_ok());
}

#[test]
fn oversized_user_css_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("user.css");
    fs::write(&path, "a".repeat(130 * 1024)).unwrap();
    assert!(validate_user_css_file(&path).is_err());
}

#[test]
fn watch_roots_include_custom_and_skills() {
    let roots = l1_watch_roots();
    assert!(roots.iter().any(|r| r.path == default_ui_custom_dir()));
}
