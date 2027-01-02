use super::*;
use tempfile::tempdir;

fn official_v1() -> UiCustomization {
    UiCustomization {
        base_app_version: "0.1.100".into(),
        appearance: AppearanceTokens {
            light: ThemePalette {
                accent: Some("#2f6fed".into()),
                bg: Some("#f8f8f8".into()),
                ..Default::default()
            },
            radius_px: Some(14),
            ..Default::default()
        },
        layout: LayoutPrefs {
            side_width_px: Some(250),
            density: Some("comfortable".into()),
            ..Default::default()
        },
        settings: official_settings_shell(),
        ..Default::default()
    }
}

fn official_v2() -> UiCustomization {
    let mut c = official_v1();
    c.base_app_version = "0.1.101".into();
    c.appearance.light.bg = Some("#f6f7f9".into()); // official tweaked bg
    c.appearance.radius_px = Some(12); // official tweaked radius
    c
}

#[test]
fn non_overlapping_upgrade_merges_automatically_and_keeps_user_edits() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let _ = load_and_reconcile(dir.path(), &v1).unwrap();

    // User customizes accent & side width (doesn't touch bg or radius).
    let mut user = v1.clone();
    user.appearance.light.accent = Some("#1f7a4c".into());
    user.layout.side_width_px = Some(210);
    save_customization(
        dir.path(),
        &v1,
        &user,
        Some("改成护眼绿，侧栏窄一点"),
        Some("浅色强调色改为护眼绿，侧栏宽度 210px"),
    )
    .unwrap();

    // App updates to v2 (official changes bg & radius).
    let state = load_and_reconcile(dir.path(), &official_v2()).unwrap();
    assert!(
        state.pending_update.is_none(),
        "no overlap means no conflict"
    );
    assert_eq!(
        state.active.appearance.light.accent.as_deref(),
        Some("#1f7a4c")
    );
    assert_eq!(state.active.layout.side_width_px, Some(210));
    assert_eq!(state.active.appearance.light.bg.as_deref(), Some("#f6f7f9"));
    assert_eq!(state.active.appearance.radius_px, Some(12));
    assert_eq!(state.intents.len(), 1);
}

#[test]
fn overlapping_upgrade_preserves_user_and_stages_conflict_for_resolution() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let _ = load_and_reconcile(dir.path(), &v1).unwrap();

    // User changes radius to 8; v2 also changes radius to 12.
    let mut user = v1.clone();
    user.appearance.radius_px = Some(8);
    save_customization(dir.path(), &v1, &user, Some("圆角小一点"), None).unwrap();

    let state = load_and_reconcile(dir.path(), &official_v2()).unwrap();
    assert_eq!(
        state.active.appearance.radius_px,
        Some(8),
        "user look stays active"
    );
    let pending = state.pending_update.expect("conflict staged");
    assert_eq!(pending.conflicts.len(), 1);
    assert_eq!(pending.conflicts[0].field, "appearance.radius_px");

    // Agent proposes a draft (e.g. keeps user's radius 8, takes v2's bg).
    let mut draft = pending.incoming.clone();
    draft.appearance.radius_px = Some(8);
    store_agent_merge_draft(dir.path(), &draft, "保留了你的 8px 圆角，采纳新版背景色").unwrap();

    let resolved = resolve_pending_update(dir.path(), UpdateResolution::ApplyDraft).unwrap();
    assert!(resolved.pending_update.is_none());
    assert_eq!(resolved.active.appearance.radius_px, Some(8));
    assert_eq!(
        resolved.active.appearance.light.bg.as_deref(),
        Some("#f6f7f9")
    );
}

#[test]
fn sanitizer_blocks_css_injection_and_clamps_numbers() {
    let mut bad = UiCustomization::default();
    bad.appearance.light.accent = Some("red; background: url(evil)".into());
    bad.appearance.dark.accent = Some("#3ecf8e".into());
    bad.appearance.radius_px = Some(999);
    bad.layout.side_width_px = Some(10);
    bad.layout.density = Some("hacked".into());

    let clean = sanitize_customization(&bad);
    assert_eq!(clean.appearance.light.accent, None);
    assert_eq!(clean.appearance.dark.accent.as_deref(), Some("#3ecf8e"));
    assert_eq!(clean.appearance.radius_px, Some(24));
    assert_eq!(clean.layout.side_width_px, Some(180));
    assert_eq!(clean.layout.density, None);
}

#[test]
fn settings_shell_drops_unknown_ids_and_keeps_appearance_reachable() {
    let mut bad = UiCustomization::default();
    bad.settings.nav.insert(
        "hacked".into(),
        SettingsNavEntry {
            visible: true,
            order: 1,
        },
    );
    bad.settings.nav.insert(
        "appearance".into(),
        SettingsNavEntry {
            visible: false,
            order: 10,
        },
    );
    bad.settings.nav.insert(
        "phone".into(),
        SettingsNavEntry {
            visible: false,
            order: 40,
        },
    );
    bad.settings.items.insert(
        "custom_shell".into(),
        SettingsItemEntry {
            visible: false,
            order: 40,
        },
    );
    bad.settings.items.insert(
        "island".into(),
        SettingsItemEntry {
            visible: true,
            order: 20,
        },
    );
    let clean = sanitize_customization(&bad);
    assert!(!clean.settings.nav.contains_key("hacked"));
    assert_eq!(
        clean.settings.nav.get("appearance").map(|e| e.visible),
        Some(true),
        "appearance must stay reachable when every nav was hidden"
    );
    assert_eq!(
        clean.settings.items.get("custom_shell").map(|e| e.visible),
        Some(true),
        "custom_shell must stay reachable for recovery"
    );
}

#[test]
fn hiding_a_settings_item_survives_round_trip_save() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let _ = load_and_reconcile(dir.path(), &v1).unwrap();
    let mut user = v1.clone();
    user.settings.items.insert(
        "island".into(),
        SettingsItemEntry {
            visible: false,
            order: 20,
        },
    );
    let saved = save_customization(
        dir.path(),
        &v1,
        &user,
        Some("把灵动岛藏起来"),
        Some("隐藏灵动岛开关"),
    )
    .unwrap();
    assert_eq!(
        saved.active.settings.items.get("island").map(|e| e.visible),
        Some(false)
    );
    assert!(saved.has_customization);
}

#[test]
fn settings_shell_upgrade_keeps_hidden_item_and_adopts_new_official_order() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let _ = load_and_reconcile(dir.path(), &v1).unwrap();

    let mut user = v1.clone();
    user.settings.items.insert(
        "island".into(),
        SettingsItemEntry {
            visible: false,
            order: 20,
        },
    );
    save_customization(dir.path(), &v1, &user, Some("藏起灵动岛"), None).unwrap();

    // v2 only reshuffles an unrelated official item; island visibility stays user-owned.
    let mut v2 = official_v2();
    v2.settings.items.insert(
        "theme".into(),
        SettingsItemEntry {
            visible: true,
            order: 3,
        },
    );
    let state = load_and_reconcile(dir.path(), &v2).unwrap();
    assert!(state.pending_update.is_none());
    assert_eq!(
        state.active.settings.items.get("island").map(|e| e.visible),
        Some(false),
        "user-hidden island survives upgrade"
    );
    assert_eq!(
        state.active.settings.items.get("theme").map(|e| e.order),
        Some(3),
        "non-overlapping official order is adopted"
    );
}

#[test]
fn settings_shell_order_conflict_keep_user_then_use_incoming() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let _ = load_and_reconcile(dir.path(), &v1).unwrap();

    let mut user = v1.clone();
    user.settings.nav.insert(
        "phone".into(),
        SettingsNavEntry {
            visible: true,
            order: 5, // user moved phone to the top
        },
    );
    save_customization(dir.path(), &v1, &user, Some("手机栏目排最前"), None).unwrap();

    let mut v2 = official_v2();
    v2.settings.nav.insert(
        "phone".into(),
        SettingsNavEntry {
            visible: true,
            order: 90, // official moved phone near the bottom
        },
    );
    let state = load_and_reconcile(dir.path(), &v2).unwrap();
    assert_eq!(
        state.active.settings.nav.get("phone").map(|e| e.order),
        Some(5),
        "user order stays active while conflict is staged"
    );
    let pending = state.pending_update.expect("order conflict staged");
    assert!(pending
        .conflicts
        .iter()
        .any(|c| c.field == "settings.nav.phone.order"));

    let kept = resolve_pending_update(dir.path(), UpdateResolution::KeepUser).unwrap();
    assert!(kept.pending_update.is_none());
    assert_eq!(
        kept.active.settings.nav.get("phone").map(|e| e.order),
        Some(5)
    );

    // Re-stage the same conflict and pick the new official value.
    write_json_atomic(&pending_path(dir.path()), &pending).unwrap();
    let adopted = resolve_pending_update(dir.path(), UpdateResolution::UseIncoming).unwrap();
    assert_eq!(
        adopted.active.settings.nav.get("phone").map(|e| e.order),
        Some(90)
    );
    assert!(!adopted.has_customization);
}

#[test]
fn corrupted_manifest_recovers_safely_and_undo_restores_previous() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    fs::write(manifest_path(dir.path()), "{not valid json").unwrap();
    let recovered = load_and_reconcile(dir.path(), &v1).unwrap();
    assert!(recovered.recovery_notice.is_some());
    assert_eq!(recovered.active.appearance.radius_px, Some(14));

    // Edit twice, then undo once.
    let mut step1 = v1.clone();
    step1.layout.side_width_px = Some(220);
    save_customization(dir.path(), &v1, &step1, None, None).unwrap();

    let mut step2 = step1.clone();
    step2.layout.side_width_px = Some(200);
    save_customization(dir.path(), &v1, &step2, None, None).unwrap();

    let undone = undo_customization(dir.path(), &v1).unwrap();
    assert_eq!(undone.active.layout.side_width_px, Some(220));
}

#[test]
fn rapid_saves_keep_snapshot_order_for_undo() {
    let dir = tempdir().unwrap();
    let v1 = official_v1();
    let _ = load_and_reconcile(dir.path(), &v1).unwrap();

    // Burst saves in the same millisecond must still undo newest-first.
    for width in [210u16, 200, 190, 180] {
        let mut next = v1.clone();
        next.layout.side_width_px = Some(width);
        save_customization(dir.path(), &v1, &next, None, None).unwrap();
    }
    let undone = undo_customization(dir.path(), &v1).unwrap();
    assert_eq!(
        undone.active.layout.side_width_px,
        Some(190),
        "undo must restore the previous save, not an older same-ms snapshot"
    );
}

#[path = "ui_custom_css_tests.rs"]
mod user_css_tests;
