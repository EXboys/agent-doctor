use super::*;
use serde_json::json;

#[test]
fn chatgpt_login_is_not_an_empty_api_key() {
    let empty = json!({"auth_mode": "apikey"});
    assert!(!codex_auth_is_chatgpt(&empty));
    let login = json!({"auth_mode": "chatgpt", "tokens": {"access_token": "x"}});
    assert!(codex_auth_is_chatgpt(&login));
}

#[test]
fn claude_oauth_file_counts_as_logged_in() {
    assert!(claude_credentials_are_oauth(
        &json!({"claudeAiOauth": {"accessToken": "x"}})
    ));
    assert!(!claude_credentials_are_oauth(&json!({"note": "empty"})));
}

#[test]
fn cursor_cli_config_counts_only_its_own_token() {
    assert!(cursor_cli_config_is_signed_in(
        &json!({"accessToken": "cli-token"})
    ));
    assert!(!cursor_cli_config_is_signed_in(&json!({"version": 1})));
}

#[test]
fn antigravity_login_marker_is_only_for_tests() {
    let dir = tempfile::tempdir().unwrap();
    crate::adapters::util::with_test_home(dir.path(), || {
        assert!(!logged_in(ANTIGRAVITY_ID));
        let marker = agy_test_login_marker();
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, "1").unwrap();
        assert!(logged_in(ANTIGRAVITY_ID));
        assert!(turn_uses_native_account(
            ANTIGRAVITY_ID,
            Some("gemini-3-flash"),
            Some("native:antigravity"),
        ));
        assert!(!turn_uses_native_account(
            ANTIGRAVITY_ID,
            Some("gemini-3-flash"),
            Some("saved-key"),
        ));
        forget_saved_login(ANTIGRAVITY_ID);
        assert!(!logged_in(ANTIGRAVITY_ID));
    });
}

#[test]
fn gemini_and_vertex_addresses_can_back_antigravity() {
    assert!(agy_url_is_gemini_api(
        "https://generativelanguage.googleapis.com/v1beta/openai/"
    ));
    assert!(agy_url_is_vertex("https://aiplatform.googleapis.com/v1"));
    assert!(!agy_url_is_gemini_api("https://api.deepseek.com/v1"));
    assert!(!agy_url_is_vertex("https://api.deepseek.com/v1"));
}

#[test]
fn cursor_subscription_requires_a_saved_login() {
    // Mode alone is not enough — same soft degrade as Qoder.
    let _ = write_mode(CURSOR_ID, MODE_SUBSCRIPTION);
    if !cli_logged_in(CURSOR_ID) {
        assert!(!is_native_subscription(CURSOR_ID));
    }
    let _ = write_mode(CURSOR_ID, "service");
}

#[test]
fn qoder_auth_dir_ignores_machine_id_and_detects_saved_user() {
    let dir = tempfile::tempdir().unwrap();
    let auth = dir.path().join(".auth");
    fs::create_dir_all(&auth).unwrap();
    fs::write(auth.join("machine_id"), "36-byte-id").unwrap();
    fs::write(auth.join(".credential-transaction"), "").unwrap();
    assert!(!qoder_auth_dir_has_user(&auth));

    fs::write(auth.join("user"), "encrypted-qoder-credential").unwrap();
    assert!(qoder_auth_dir_has_user(&auth));
}

#[test]
fn chatgpt_auth_replaces_the_isolated_home_and_skips_an_api_key() {
    let root = std::env::temp_dir().join(format!(
        "agent-doctor-auth-copy-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = fs::remove_dir_all(&root);
    let global = root.join("global");
    let isolated = root.join("isolated");
    fs::create_dir_all(&global).unwrap();
    fs::create_dir_all(&isolated).unwrap();
    let src = global.join("auth.json");
    fs::write(
        &src,
        r#"{"auth_mode":"chatgpt","tokens":{"access_token":"new"}}"#,
    )
    .unwrap();
    fs::write(
        isolated.join("auth.json"),
        r#"{"auth_mode":"chatgpt","tokens":{"access_token":"old"}}"#,
    )
    .unwrap();
    assert!(copy_chatgpt_auth_file(&src, &isolated));
    let copied = fs::read_to_string(isolated.join("auth.json")).unwrap();
    assert!(copied.contains("new"), "{copied}");
    assert!(!copied.contains("old"));
    fs::write(&src, r#"{"auth_mode":"apikey"}"#).unwrap();
    assert!(!copy_chatgpt_auth_file(&src, &isolated));
    assert!(fs::read_to_string(isolated.join("auth.json"))
        .unwrap()
        .contains("new"));
    assert!(!copy_chatgpt_auth_file(&src, &global));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn visible_whenever_installed_or_already_using_subscription() {
    assert!(account_row_visible(false, false, true));
    assert!(account_row_visible(false, true, true));
    assert!(account_row_visible(true, false, false));
    assert!(!account_row_visible(false, true, false));
}

#[test]
fn strip_removes_the_provider_address_and_keeps_other_settings() {
    let mut root = json!({
        "anthropicBaseUrl": "https://api.example/anthropic",
        "theme": "dark",
        "env": {
            "ANTHROPIC_API_KEY": "sk",
            "ANTHROPIC_BASE_URL": "https://api.example/anthropic",
            "ANTHROPIC_MODEL": "claude-sonnet-5",
            "OTHER": "keep"
        }
    });
    strip_claude_provider_keys(&mut root);
    assert!(root.get("anthropicBaseUrl").is_none());
    assert_eq!(root["theme"], "dark");
    assert!(root["env"].get("ANTHROPIC_API_KEY").is_none());
    assert_eq!(root["env"]["ANTHROPIC_MODEL"], "claude-sonnet-5");
    assert_eq!(root["env"]["OTHER"], "keep");
}

#[test]
fn login_output_url_is_taken_without_the_trailing_punctuation() {
    assert_eq!(
        first_login_url("open https://auth.openai.com/codex/device).\n"),
        Some("https://auth.openai.com/codex/device".to_string())
    );
    assert_eq!(first_login_url("no link"), None);
}

#[test]
fn windows_codex_login_opens_the_printed_page_itself() {
    assert!(printed_login_url_is_ours(CODEX_ID, true));
    assert!(!printed_login_url_is_ours(CLAUDE_ID, true));
    assert!(!printed_login_url_is_ours(CODEX_ID, false));
    assert!(!printed_login_url_is_ours("qoder", true));
}

#[test]
fn codex_login_banner_points_at_the_authorize_page() {
    let banner = "Starting local login server on http://localhost:1455.\nIf your browser did not open, navigate to this URL to authenticate:\n\nhttps://auth.openai.com/oauth/authorize?x=1\n";
    assert_eq!(
        first_login_url(banner).as_deref(),
        Some("https://auth.openai.com/oauth/authorize?x=1")
    );
}

#[test]
fn authorize_url_keeps_redirect_uri_past_every_ampersand() {
    let url = "https://auth.openai.com/oauth/authorize?response_type=code&client_id=app&redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback&state=abc";
    let banner = format!(
        "Starting local login server on http://localhost:1455.\nIf your browser did not open, navigate to this URL to authenticate:\n\n{url}\n"
    );
    assert_eq!(first_login_url(&banner).as_deref(), Some(url));
}

#[test]
fn only_the_browser_codex_started_is_closed() {
    let processes = vec![
        ProcessRow {
            pid: 1,
            parent: 0,
            exe: "node.exe".to_string(),
        },
        ProcessRow {
            pid: 2,
            parent: 1,
            exe: "codex.exe".to_string(),
        },
        ProcessRow {
            pid: 3,
            parent: 2,
            exe: r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_string(),
        },
        ProcessRow {
            pid: 4,
            parent: 3,
            exe: "chrome.exe".to_string(),
        },
        ProcessRow {
            pid: 5,
            parent: 2,
            exe: "msedgewebview2.exe".to_string(),
        },
        ProcessRow {
            pid: 9,
            parent: 8,
            exe: "chrome.exe".to_string(),
        },
    ];
    assert_eq!(spawned_browser_pids(1, &processes), vec![3, 4]);
}

#[test]
fn login_page_stays_with_the_tool_unless_its_open_failed() {
    let codex = "Starting local login server on http://localhost:1455.\nIf your browser did not open, navigate to this URL to authenticate:\n\nhttps://auth.openai.com/oauth/authorize?x=1\n";
    let claude = "Opening browser to sign in…\nhttps://claude.com/cai/oauth/authorize?x=1\nPaste code here if prompted > ";
    assert!(!login_url_should_open(codex));
    assert!(!login_url_should_open(claude));
    assert!(login_url_should_open(
        "failed to open browser for login URL: no display\nhttps://auth.openai.com/oauth/authorize?x=1\n"
    ));
    assert!(login_url_should_open(
        "Couldn't open your browser. Visit https://claude.com/cai/oauth/authorize?x=1\n"
    ));
}

#[test]
fn login_output_url_waits_until_the_address_is_finished() {
    let partial =
        "https://auth.openai.com/oauth/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth";
    assert_eq!(first_login_url(partial), None);
    assert_eq!(
        first_login_url(&format!("{partial}&state=abc\n")),
        Some(format!("{partial}&state=abc"))
    );
}

#[test]
fn workbuddy_log_distinguishes_real_login_from_anonymous_api_key_session() {
    let anon = "[Info] [AuthenticationManager] [AuthDoInitProbe] stage=fastPathBeforeEmit uid=anonymous_vv_thbz8 hasAccessToken=true\n";
    assert!(!workbuddy_log_text_is_signed_in(anon));

    let empty = "[Info] [AuthenticationManager] [AuthDoInitProbe] stage=fastPathBeforeEmit uid=<none> hasAccessToken=false\n";
    assert!(!workbuddy_log_text_is_signed_in(empty));

    let real = "[Info] [AuthenticationSessionListener] [auth_success: wx_user_12345] 认证成功\n";
    assert!(workbuddy_log_text_is_signed_in(real));

    let signed_out =
        format!("{real}[Info] [AuthenticationManager] userId changed: wx_user_12345 -> <empty>\n");
    assert!(!workbuddy_log_text_is_signed_in(&signed_out));
}

#[test]
fn zcode_and_dsh_credentials_detect_only_real_sign_ins() {
    assert!(!zcode_credentials_are_signed_in(
        &json!({"web-remote-control:external-relay:pass_hash": "hash"})
    ));
    assert!(zcode_credentials_are_signed_in(
        &json!({"oauth:zai:access_token": "enc-tok"})
    ));
    assert!(!zcode_cli_credentials_are_signed_in(
        &json!({"oauth:zai:access_token": "enc-tok", "zcodejwttoken": "jwt"})
    ));
    assert!(!zcode_cli_credentials_are_signed_in(
        &json!({"account-provider:account:bigmodel-start-plan:identity": "u_desktop"})
    ));
    assert!(zcode_cli_credentials_are_signed_in(
        &json!({"account-provider:account:zai-individual-coding-plan:identity": "u_123"})
    ));

    assert!(!dsh_credentials_are_signed_in("{}\n"));
    assert!(dsh_credentials_are_signed_in(
        "deepseek:\n  access_token: tok-123\n"
    ));
}

#[test]
fn zcode_family_sync_accepts_both_login_key_shapes() {
    use crate::adapters::util::with_test_home;

    let dir = tempfile::tempdir().unwrap();
    with_test_home(dir.path(), || {
        let zcode_v2 = dir.path().join(".zcode/v2");
        fs::create_dir_all(&zcode_v2).unwrap();
        let creds_path = zcode_v2.join("credentials.json");

        // An oauth token alone never clears the sync flag.
        fs::write(
            &creds_path,
            r#"{"oauth:bigmodel:access_token":"tok","zcodejwttoken":"jwt"}"#,
        )
        .unwrap();
        assert!(zcode_needs_family_sync("bigmodel"));

        // `zcode login bigmodel` saves the plain family key.
        fs::write(
            &creds_path,
            r#"{"account-provider:bigmodel:identity":"id-1"}"#,
        )
        .unwrap();
        assert!(!zcode_needs_family_sync("bigmodel"));
        assert!(zcode_needs_family_sync("zai"));

        // The desktop registry saves the account-prefixed key.
        fs::write(
            &creds_path,
            r#"{"account-provider:account:bigmodel-individual-coding-plan:identity":"id-2"}"#,
        )
        .unwrap();
        assert!(!zcode_needs_family_sync("bigmodel"));
        assert!(zcode_needs_family_sync("zai"));

        // Desktop-only start-plan entries never clear the sync flag.
        fs::write(
            &creds_path,
            r#"{"account-provider:account:bigmodel-start-plan:identity":"id-3"}"#,
        )
        .unwrap();
        assert!(zcode_needs_family_sync("bigmodel"));
    });
}

#[test]
fn zcode_login_output_reason_keeps_the_error_not_the_url() {
    let tail: LoginOutputTail = Arc::new(std::sync::Mutex::new(
        "Open this URL to sign in:\nhttps://bigmodel.cn/login?appId=zcode&redirect=x\nError: fetch failed\n"
            .to_string(),
    ));
    let reason = zcode_login_output_reason(&tail);
    assert!(reason.contains("Error: fetch failed"), "{reason}");
    assert!(!reason.contains("https://"), "{reason}");

    let empty: LoginOutputTail = Arc::new(std::sync::Mutex::new(String::new()));
    assert!(zcode_login_output_reason(&empty).contains("没有留下任何输出"));
}

#[test]
fn explicit_native_provider_pin_follows_actual_login_state() {
    use crate::adapters::util::with_test_home;

    let dir = tempfile::tempdir().unwrap();
    with_test_home(dir.path(), || {
        // Not logged in: `native:qoder` is refused and does not pretend to be subscribed.
        assert!(!is_runtime_logged_in("qoder"));
        assert!(!turn_uses_native_account(
            "qoder",
            Some("auto"),
            Some("native:qoder")
        ));

        // Sign Qoder in: `native:qoder` activates the account even when mode is "service",
        // while an explicit saved provider id (`pp_1`) keeps using that saved provider.
        let auth = dir.path().join(".qoder/.auth");
        fs::create_dir_all(&auth).unwrap();
        fs::write(auth.join("user"), "cred").unwrap();
        assert!(is_runtime_logged_in("qoder"));
        assert!(turn_uses_native_account(
            "qoder",
            Some("auto"),
            Some("native:qoder")
        ));
        assert!(!turn_uses_native_account(
            "qoder",
            Some("deepseek-flash"),
            Some("pp_1")
        ));

        // Stashed Codex ChatGPT auth still counts as logged in while a gateway is active.
        let stash = dir.path().join(".agent-doctor/codex-chatgpt-auth.json");
        fs::create_dir_all(stash.parent().unwrap()).unwrap();
        fs::write(
            &stash,
            r#"{"auth_mode":"chatgpt","tokens":{"access_token":"tok"}}"#,
        )
        .unwrap();
        assert!(is_runtime_logged_in("codex"));
        assert!(turn_uses_native_account(
            "codex",
            Some("gpt-5.6-sol"),
            Some("native:codex")
        ));
    });
}

#[test]
fn detects_qoder_and_cursor_desktop_ide_sign_ins() {
    use crate::adapters::util::with_test_home;

    let dir = tempfile::tempdir().unwrap();
    with_test_home(dir.path(), || {
        assert_eq!(qoder_desktop_login_kind(), None);

        let qoder_cn_status = dir
            .path()
            .join("Library/Application Support/QoderCN/SharedClientCache/cache/status.json");
        fs::create_dir_all(qoder_cn_status.parent().unwrap()).unwrap();
        fs::write(&qoder_cn_status, r#"{"logged_in":true,"username":"u1"}"#).unwrap();
        assert_eq!(qoder_desktop_login_kind(), Some(QoderDesktopKind::Cn));

        let cursor_db = dir
            .path()
            .join("Library/Application Support/Cursor/User/globalStorage/state.vscdb");
        fs::create_dir_all(cursor_db.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&cursor_db).unwrap();
        conn.execute(
            "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
            [],
        )
        .unwrap();
        assert!(!cursor_state_db_has_token(&cursor_db));
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES ('cursorAuth/accessToken', 'jwt-tok')",
            [],
        )
        .unwrap();
        drop(conn);
        assert!(cursor_state_db_has_token(&cursor_db));
        assert_eq!(desktop_login_state("cursor"), (true, true));
    });
}

#[test]
fn workbuddy_sign_in_survives_anonymous_api_key_log_and_clears_on_sign_out() {
    use crate::adapters::util::with_test_home;

    let dir = tempfile::tempdir().unwrap();
    with_test_home(dir.path(), || {
        let day = dir.path().join(".codebuddy/logs/2026-11-18");
        fs::create_dir_all(&day).unwrap();
        let real_log = day.join("01_login.log");
        fs::write(
            &real_log,
            "[Info] [AuthenticationSessionListener] [auth_success: wx_user_88] 认证成功\n",
        )
        .unwrap();
        thread::sleep(Duration::from_millis(20));
        let anon_log = day.join("02_apikey.log");
        fs::write(
            &anon_log,
            "[Info] [AuthenticationSessionListener] [auth_success: anonymous_abc] 认证成功\n",
        )
        .unwrap();
        assert!(is_runtime_logged_in("workbuddy"));

        forget_saved_login("workbuddy");
        assert!(!is_runtime_logged_in("workbuddy"));

        record_workbuddy_login_marker(&dir.path().join(".codebuddy"));
        assert!(is_runtime_logged_in("workbuddy"));
    });
}

#[test]
fn zcode_sign_in_and_sign_out_roundtrip_preserves_non_auth_keys() {
    use crate::adapters::util::with_test_home;

    let dir = tempfile::tempdir().unwrap();
    with_test_home(dir.path(), || {
        let zcode_v2 = dir.path().join(".zcode/v2");
        fs::create_dir_all(&zcode_v2).unwrap();
        let creds_path = zcode_v2.join("credentials.json");

        // Desktop-only sign-in shows desktop_logged_in + needs_sync, not CLI-ready.
        fs::write(
            &creds_path,
            r#"{"web-remote-control:external-relay:pass_hash":"keep","oauth:bigmodel:access_token":"tok","zcodejwttoken":"jwt"}"#,
        )
        .unwrap();
        assert!(!is_runtime_logged_in("zcode"));
        assert_eq!(desktop_login_state("zcode"), (true, true));

        // CLI Coding Plan identity marks ZCode CLI-ready and clears needs_sync.
        fs::write(
            &creds_path,
            r#"{"web-remote-control:external-relay:pass_hash":"keep","oauth:bigmodel:access_token":"tok","zcodejwttoken":"jwt","account-provider:account:bigmodel-individual-coding-plan:identity":"cli-id"}"#,
        )
        .unwrap();
        assert!(is_runtime_logged_in("zcode"));
        assert_eq!(desktop_login_state("zcode"), (true, false));
        assert!(turn_uses_native_account(
            "zcode",
            Some("GLM-5.3"),
            Some("native:zcode")
        ));

        forget_saved_login("zcode");
        assert!(!is_runtime_logged_in("zcode"));
        assert_eq!(desktop_login_state("zcode"), (false, false));
        let after: Value = serde_json::from_str(&fs::read_to_string(&creds_path).unwrap()).unwrap();
        assert_eq!(after["web-remote-control:external-relay:pass_hash"], "keep");
        assert!(after.get("zcodejwttoken").is_none());
        assert!(after.get("oauth:bigmodel:access_token").is_none());
        assert!(after
            .get("account-provider:account:bigmodel-individual-coding-plan:identity")
            .is_none());
    });
}

#[test]
fn zcode_detects_zaicn_desktop_tokens_and_auto_populates_models_on_scan() {
    use crate::adapters::util::with_test_home;

    let dir = tempfile::tempdir().unwrap();
    with_test_home(dir.path(), || {
        let zcode_v2 = dir.path().join(".zcode/v2");
        fs::create_dir_all(&zcode_v2).unwrap();
        let creds_path = zcode_v2.join("credentials.json");

        // Newer ZCode desktop stores `oauth:zaicn:accesstoken` (or `access_token`).
        fs::write(&creds_path, r#"{"oauth:zaicn:accesstoken":"tok"}"#).unwrap();
        assert!(zcode_desktop_logged_in());
        assert!(!is_runtime_logged_in("zcode"));
        assert_eq!(desktop_login_state("zcode"), (true, true));
        assert_eq!(zcode_preferred_family(), "bigmodel");

        // Once CLI login records `account-provider:*:identity`, scanning surfaces
        // subscription mode and models even without pre-seeded settings.db meta.
        fs::write(
            &creds_path,
            r#"{"oauth:zaicn:access_token":"tok","account-provider:account:bigmodel-individual-coding-plan:identity":"cli-id"}"#,
        )
        .unwrap();
        let r = row(ZCODE_ID, true, "");
        assert!(r.logged_in);
        assert!(r.using_subscription);
        assert!(!r.models.is_empty());
    });
}
