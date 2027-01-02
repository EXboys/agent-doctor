use super::*;
use tempfile::tempdir;

#[test]
fn user_css_missing_file_reads_empty_and_state_defaults_enabled() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let state = load_and_reconcile(dir.path(), &v1).unwrap();
    assert_eq!(state.user_css, "");
    assert!(state.user_css_enabled);
}

#[test]
fn user_css_cap_rejects_oversized_writes_and_ignores_oversized_files() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let big = "a".repeat(MAX_USER_CSS_BYTES + 1);
    assert!(save_user_css(dir.path(), &v1, &big, None).is_err());
    assert!(!dir.path().join("user.css").exists());
    let exact = "b".repeat(MAX_USER_CSS_BYTES);
    let state = save_user_css(dir.path(), &v1, &exact, None).unwrap();
    assert_eq!(state.user_css.len(), MAX_USER_CSS_BYTES);
    fs::write(dir.path().join("user.css"), &big).unwrap();
    assert_eq!(read_user_css(dir.path()), "");
}

#[test]
fn user_css_null_bytes_are_stripped() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let state = save_user_css(
        dir.path(),
        &v1,
        "[data-ad=\"sidebar\"]{display:none}\0",
        None,
    )
    .unwrap();
    assert!(!state.user_css.contains('\0'));
    assert_eq!(state.user_css, "[data-ad=\"sidebar\"]{display:none}");
    fs::write(dir.path().join("user.css"), b"a{}\0b{}").unwrap();
    assert_eq!(read_user_css(dir.path()), "a{}b{}");
}

#[test]
fn user_css_is_snapshotted_undone_and_reset() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let _ = load_and_reconcile(dir.path(), &v1).unwrap();
    save_user_css(
        dir.path(),
        &v1,
        "[data-ad=\"sidebar\"]{width:200px}",
        Some("侧栏窄一点"),
    )
    .unwrap();
    let second =
        save_user_css(dir.path(), &v1, "[data-ad=\"topbar\"]{display:none}", None).unwrap();
    assert_eq!(second.user_css, "[data-ad=\"topbar\"]{display:none}");
    assert!(second.has_customization);
    assert!(second
        .intents
        .iter()
        .any(|i| i.changed_fields == vec!["user_css".to_string()]));
    assert!(second.intents.iter().any(|i| i.user_prompt == "侧栏窄一点"));

    let undone = undo_customization(dir.path(), &v1).unwrap();
    assert_eq!(undone.user_css, "[data-ad=\"sidebar\"]{width:200px}");

    let reset = reset_customization(dir.path(), &v1).unwrap();
    assert_eq!(reset.user_css, "");
    assert!(!reset.has_customization);
    let restored = undo_customization(dir.path(), &v1).unwrap();
    assert_eq!(restored.user_css, "[data-ad=\"sidebar\"]{width:200px}");
}

#[test]
fn user_css_toggle_preserves_content_and_can_be_undone() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    save_user_css(dir.path(), &v1, "body{color:red}", None).unwrap();
    let off = set_user_css_enabled(dir.path(), &v1, false).unwrap();
    assert!(!off.user_css_enabled);
    assert_eq!(off.user_css, "body{color:red}");
    assert_eq!(
        fs::read_to_string(dir.path().join("user.css")).unwrap(),
        "body{color:red}"
    );
    let reloaded = load_and_reconcile(dir.path(), &v1).unwrap();
    assert!(!reloaded.user_css_enabled);
    let on = set_user_css_enabled(dir.path(), &v1, true).unwrap();
    assert!(on.user_css_enabled);
    set_user_css_enabled(dir.path(), &v1, false).unwrap();
    let undone = undo_customization(dir.path(), &v1).unwrap();
    assert!(undone.user_css_enabled);
    assert_eq!(undone.user_css, "body{color:red}");
}

#[test]
fn user_css_clear_empties_file_and_undo_brings_it_back() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    save_user_css(dir.path(), &v1, "body{color:red}", None).unwrap();
    let cleared = clear_user_css(dir.path(), &v1).unwrap();
    assert_eq!(cleared.user_css, "");
    let undone = undo_customization(dir.path(), &v1).unwrap();
    assert_eq!(undone.user_css, "body{color:red}");
}

#[test]
fn old_manifest_and_old_snapshots_without_user_css_still_load() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let _ = load_and_reconcile(dir.path(), &v1).unwrap();
    let mut custom = v1.clone();
    custom.layout.side_width_px = Some(200);
    save_customization(dir.path(), &v1, &custom, None, None).unwrap();
    // Old-format snapshot: plain UiCustomization without user_css fields.
    let snaps = dir.path().join("snapshots");
    for entry in fs::read_dir(&snaps).unwrap().flatten() {
        let raw = fs::read_to_string(entry.path()).unwrap();
        assert!(
            raw.contains("user_css"),
            "new snapshots carry the user.css layer"
        );
    }
    let old = serde_json::to_string_pretty(&v1).unwrap();
    fs::write(snaps.join("00000000000000000001-0000.json"), old).unwrap();
    let manifest = fs::read_to_string(dir.path().join("manifest.json")).unwrap();
    assert!(
        !manifest.contains("user_css"),
        "manifest.json schema stays unchanged"
    );
    save_user_css(dir.path(), &v1, "body{color:red}", None).unwrap();
    // Undo back through the manifest save, then to the old snapshot.
    let a = undo_customization(dir.path(), &v1).unwrap();
    assert_eq!(a.active.layout.side_width_px, Some(200));
    let b = undo_customization(dir.path(), &v1).unwrap();
    assert_eq!(b.active.layout.side_width_px, v1.layout.side_width_px);
    let c = undo_customization(dir.path(), &v1).unwrap();
    assert_eq!(
        c.user_css, "",
        "old snapshot restores the pre-user.css state"
    );
    let state = load_and_reconcile(dir.path(), &v1).unwrap();
    assert!(state.user_css_enabled);
}

#[test]
fn concurrent_manifest_and_user_css_writes_do_not_corrupt_files() {
    let dir = tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let v1 = official_v1();
    let _ = load_and_reconcile(&root, &v1).unwrap();
    let mut handles = Vec::new();
    for i in 0..4 {
        let root = root.clone();
        let v1 = v1.clone();
        handles.push(std::thread::spawn(move || {
            for w in 0..10u16 {
                if i % 2 == 0 {
                    let mut next = v1.clone();
                    next.layout.side_width_px = Some(180 + w);
                    save_customization(&root, &v1, &next, None, None).unwrap();
                } else {
                    save_user_css(&root, &v1, &format!("body{{order:{w}}}"), None).unwrap();
                }
                let raw = fs::read_to_string(root.join("manifest.json")).unwrap();
                serde_json::from_str::<UiCustomization>(&raw).unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
}
