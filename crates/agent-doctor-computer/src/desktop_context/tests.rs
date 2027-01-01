use super::privacy::{check_window_privacy, PrivacyDecision};
use super::text::{clean_and_budget_text, denoise_lines, sanitize_context_url};
use agent_doctor_core::computer_prefs::ComputerPrivacy;
use agent_doctor_core::store::desktop_context::DesktopContextPrefs;

#[test]
fn privacy_blocks_disabled_paused_password_managers_and_incognito() {
    let comp = ComputerPrivacy::default();
    let mut prefs = DesktopContextPrefs::default();

    // Text-only memory is enabled by default; users can explicitly disable it.
    assert!(!prefs.allow_visual);
    assert_eq!(
        check_window_privacy(&prefs, &comp, "com.apple.Terminal", "终端", "dev", &[]),
        PrivacyDecision::Allowed
    );
    prefs.enabled = false;
    assert_eq!(
        check_window_privacy(&prefs, &comp, "com.apple.Terminal", "终端", "dev", &[]),
        PrivacyDecision::Disabled
    );

    prefs.enabled = true;
    prefs.paused = true;
    assert_eq!(
        check_window_privacy(&prefs, &comp, "com.apple.Terminal", "终端", "dev", &[]),
        PrivacyDecision::Paused
    );

    prefs.paused = false;
    // Built-in password manager forced even if comp.use_default_excludes is false
    let comp_no_def = ComputerPrivacy {
        use_default_excludes: false,
        exclude_apps: vec!["Slack".into()],
        strict_single_app: false,
    };
    assert_eq!(
        check_window_privacy(
            &prefs,
            &comp_no_def,
            "com.1password.1password",
            "1Password",
            "Vault",
            &[]
        ),
        PrivacyDecision::ExcludedApp
    );
    // Union with computer-prefs exclude_apps
    assert_eq!(
        check_window_privacy(
            &prefs,
            &comp_no_def,
            "com.tinyspeck.slackmacgap",
            "Slack",
            "general",
            &[]
        ),
        PrivacyDecision::ExcludedApp
    );
    // Own app skipped
    assert_eq!(
        check_window_privacy(
            &prefs,
            &comp,
            "com.agentdoctor.desktop",
            "Agent Doctor",
            "Ask",
            &[]
        ),
        PrivacyDecision::OwnApp
    );
    // Unknown app refused
    assert_eq!(
        check_window_privacy(&prefs, &comp, "", "", "Untitled", &[]),
        PrivacyDecision::UnknownApp
    );
    // Browser incognito window blocked
    assert_eq!(
        check_window_privacy(
            &prefs,
            &comp,
            "com.google.Chrome",
            "Google Chrome",
            "Search - 无痕窗口",
            &[]
        ),
        PrivacyDecision::PrivateBrowserWindow
    );
    assert_eq!(
        check_window_privacy(
            &prefs,
            &comp,
            "com.apple.Safari",
            "Safari",
            "Example",
            &["Private Browsing".into()]
        ),
        PrivacyDecision::PrivateBrowserWindow
    );
    // Normal app allowed
    assert_eq!(
        check_window_privacy(
            &prefs,
            &comp,
            "com.apple.Terminal",
            "终端",
            "dev-server",
            &[]
        ),
        PrivacyDecision::Allowed
    );
}

#[test]
fn denoise_and_secret_redaction_and_url_sanitization() {
    let lines = vec![
        "   hello   world  ".into(),
        "hello world".into(), // adjacent duplicate removed
        "   ".into(),
        "OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnop".into(),
        "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9".into(),
    ];
    assert_eq!(denoise_lines(&lines).lines().count(), 3);

    let (cleaned, truncated) = clean_and_budget_text(&lines, 4096);
    assert!(!truncated);
    assert!(!cleaned.contains("sk-proj-1234567890"));
    assert!(!cleaned.contains("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"));
    assert!(cleaned.contains("[已隐藏]"));

    let url = sanitize_context_url("https://alice:supersecret@example.com/docs?token=abc");
    assert!(!url.contains("supersecret"));
    assert!(!url.contains("alice"));
    assert!(url.contains("example.com"));
}

#[test]
fn ipc_handlers_enforce_disabled_and_paused_gating() {
    use agent_doctor_core::store::desktop_context::{
        save_prefs_at, DesktopContextStore, NewSnapshot, DESKTOP_CONTEXT_DB_ENV,
    };
    use serde_json::json;

    let dir = std::env::temp_dir().join(format!("ad-ctx-ipc-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("desktop-context.db");
    let prefs_path = dir.join("desktop-context.json");
    std::env::set_var(DESKTOP_CONTEXT_DB_ENV, &db_path);

    // Missing preferences -> default text-only memory is active.
    let default_hist = super::try_handle_ipc("screen_history_search", &json!({}))
        .unwrap()
        .unwrap();
    assert_eq!(default_hist["status"], json!("ok"));

    // Explicitly disabled -> no reads
    save_prefs_at(
        &prefs_path,
        &DesktopContextPrefs {
            enabled: false,
            ..Default::default()
        },
    )
    .unwrap();
    let cur_off = super::try_handle_ipc("screen_current", &json!({}))
        .unwrap()
        .unwrap();
    assert_eq!(cur_off["status"], json!("disabled"));
    let hist_off = super::try_handle_ipc("screen_history_search", &json!({}))
        .unwrap()
        .unwrap();
    assert_eq!(hist_off["status"], json!("disabled"));

    // Seed one snapshot in temp DB
    let now = agent_doctor_core::store::desktop_context::now_unix_ms();
    let store = DesktopContextStore::open(&db_path).unwrap();
    let id = store
        .insert_or_dedup(
            &NewSnapshot {
                captured_at: now,
                app_id: "com.apple.Terminal".into(),
                app_name: "终端".into(),
                title: "dev".into(),
                url: String::new(),
                window_key: "w_test".into(),
                text: "监听端口报错 EADDRINUSE".into(),
                content_hash: String::new(),
                truncated: false,
            },
            120,
        )
        .unwrap()
        .unwrap();

    // Enabled + paused -> blocks history reads
    save_prefs_at(
        &prefs_path,
        &DesktopContextPrefs {
            enabled: true,
            paused: true,
            ..Default::default()
        },
    )
    .unwrap();
    let hist_paused = super::try_handle_ipc("screen_history_search", &json!({ "query": "报错" }))
        .unwrap()
        .unwrap();
    assert_eq!(hist_paused["status"], json!("paused"));

    // Enabled + unpaused -> returns the seeded snapshot
    save_prefs_at(
        &prefs_path,
        &DesktopContextPrefs {
            enabled: true,
            paused: false,
            ..Default::default()
        },
    )
    .unwrap();
    let hist_ok = super::try_handle_ipc("screen_history_search", &json!({ "query": "报错" }))
        .unwrap()
        .unwrap();
    assert_eq!(hist_ok["status"], json!("ok"));
    assert_eq!(hist_ok["results"].as_array().unwrap().len(), 1);
    assert_eq!(hist_ok["results"][0]["id"], json!(id));

    std::env::remove_var(DESKTOP_CONTEXT_DB_ENV);
    let _ = std::fs::remove_dir_all(&dir);
}
