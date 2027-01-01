use super::*;
use tempfile::TempDir;

fn sample_snap(
    ts: i64,
    app_id: &str,
    app_name: &str,
    title: &str,
    win: &str,
    text: &str,
) -> NewSnapshot {
    NewSnapshot {
        captured_at: ts,
        app_id: app_id.into(),
        app_name: app_name.into(),
        title: title.into(),
        url: String::new(),
        window_key: win.into(),
        text: text.into(),
        content_hash: compute_content_hash(title, "", text),
        truncated: false,
    }
}

#[test]
fn prefs_default_text_only_and_roundtrip_explicit_path() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("desktop-context.json");
    let def = load_prefs_at(&path);
    assert!(def.enabled);
    assert!(def.is_capturing_active());
    assert!(!def.paused);
    assert_eq!(def.retention_minutes, 120);
    assert!(!def.allow_visual);

    let updated = DesktopContextPrefs {
        enabled: true,
        paused: true,
        retention_minutes: 60,
        allow_visual: true,
        exclude_apps: vec!["WeChat".into(), "wechat.app".into(), "Safari".into()],
        generation: 7,
    };
    save_prefs_at(&path, &updated).unwrap();
    let loaded = load_prefs_at(&path);
    assert!(loaded.enabled);
    assert!(loaded.paused);
    assert!(!loaded.is_capturing_active());
    assert_eq!(loaded.retention_minutes, 60);
    assert_eq!(loaded.exclude_apps, vec!["WeChat", "Safari"]);
    assert_eq!(loaded.generation, 7);

    // Preserve explicit user opt-out across reloads.
    let disabled = DesktopContextPrefs {
        enabled: false,
        ..Default::default()
    };
    save_prefs_at(&path, &disabled).unwrap();
    assert!(!load_prefs_at(&path).enabled);

    // Partial preferences inherit defaults; damaged saved preferences fail closed.
    std::fs::write(&path, "{}").unwrap();
    assert_eq!(load_prefs_at(&path), DesktopContextPrefs::default());
    std::fs::write(&path, "{broken").unwrap();
    let corrupt = load_prefs_at(&path);
    assert!(!corrupt.enabled);
    assert!(!corrupt.allow_visual);
    assert!(!load_prefs_at(dir.path()).enabled);
}

#[test]
fn insert_dedup_and_reinsert_after_expiry() {
    let dir = TempDir::new().unwrap();
    let store = DesktopContextStore::open(&dir.path().join("ctx.db")).unwrap();
    let base = 1_700_000_000_000i64;

    let s1 = sample_snap(
        base,
        "com.apple.Terminal",
        "终端",
        "dev",
        "w1",
        "Error: EADDRINUSE",
    );
    let id1 = store.insert_or_dedup(&s1, 120).unwrap();
    assert!(id1.is_some());

    // Same window + same content within TTL -> deduplicated
    let s2 = sample_snap(
        base + 15_000,
        "com.apple.Terminal",
        "终端",
        "dev",
        "w1",
        "Error: EADDRINUSE",
    );
    assert_eq!(store.insert_or_dedup(&s2, 120).unwrap(), None);
    assert_eq!(store.count().unwrap(), 1);

    // Changed content -> inserted
    let s3 = sample_snap(
        base + 30_000,
        "com.apple.Terminal",
        "终端",
        "dev",
        "w1",
        "Server listening on 3001",
    );
    assert!(store.insert_or_dedup(&s3, 120).unwrap().is_some());
    assert_eq!(store.count().unwrap(), 2);

    // After TTL expires, old rows are pruned and same content is saved fresh
    let after_ttl = base + 121 * 60_000;
    let s4 = sample_snap(
        after_ttl,
        "com.apple.Terminal",
        "终端",
        "dev",
        "w1",
        "Error: EADDRINUSE",
    );
    assert!(store.insert_or_dedup(&s4, 120).unwrap().is_some());
    assert_eq!(store.count().unwrap(), 1);
}

#[test]
fn search_fts5_english_and_two_char_chinese_and_pagination() {
    let dir = TempDir::new().unwrap();
    let store = DesktopContextStore::open(&dir.path().join("ctx.db")).unwrap();
    let now = 1_700_000_000_000i64;

    let id_a = store
        .insert_or_dedup(
            &sample_snap(
                now - 60_000,
                "com.apple.Terminal",
                "终端",
                "build",
                "w1",
                "编译报错：找不到模块 EADDRINUSE",
            ),
            120,
        )
        .unwrap()
        .unwrap();
    let id_b = store
        .insert_or_dedup(
            &sample_snap(
                now - 30_000,
                "com.google.Chrome",
                "Chrome",
                "Docs",
                "w2",
                "SQLite FTS5 trigram search guide",
            ),
            120,
        )
        .unwrap()
        .unwrap();
    let _id_c = store
        .insert_or_dedup(
            &sample_snap(
                now - 10_000,
                "com.apple.Terminal",
                "终端",
                "test",
                "w3",
                "所有测试通过，没有报错",
            ),
            120,
        )
        .unwrap()
        .unwrap();

    // 3+ char English FTS5 trigram query
    let en = store
        .search(
            &HistoryQuery {
                query: Some("EADDRINUSE".into()),
                since_minutes: 120,
                limit: 5,
                ..Default::default()
            },
            now,
            120,
        )
        .unwrap();
    assert_eq!(en.results.len(), 1);
    assert_eq!(en.results[0].id, id_a);

    // 2-char Chinese query (fallback instr)
    let zh = store
        .search(
            &HistoryQuery {
                query: Some("报错".into()),
                since_minutes: 120,
                limit: 5,
                ..Default::default()
            },
            now,
            120,
        )
        .unwrap();
    assert_eq!(zh.results.len(), 2);

    // Multi-term intersection (2-char Chinese + 3+ char English)
    let combo = store
        .search(
            &HistoryQuery {
                query: Some("报错 EADDRINUSE".into()),
                since_minutes: 120,
                limit: 5,
                ..Default::default()
            },
            now,
            120,
        )
        .unwrap();
    assert_eq!(combo.results.len(), 1);
    assert_eq!(combo.results[0].id, id_a);

    // Timeline with limit=2 + cursor pagination
    let p1 = store
        .search(
            &HistoryQuery {
                since_minutes: 120,
                limit: 2,
                ..Default::default()
            },
            now,
            120,
        )
        .unwrap();
    assert_eq!(p1.results.len(), 2);
    assert!(p1.next_cursor.is_some());
    let cursor = parse_cursor(p1.next_cursor.as_deref().unwrap());
    let p2 = store
        .search(
            &HistoryQuery {
                since_minutes: 120,
                limit: 2,
                cursor,
                ..Default::default()
            },
            now,
            120,
        )
        .unwrap();
    assert_eq!(p2.results.len(), 1);
    assert_eq!(p2.results[0].id, id_a);
    assert!(p2.next_cursor.is_none());

    // Excluded app filtering on search and get_by_id
    let filtered = store
        .search(
            &HistoryQuery {
                since_minutes: 120,
                limit: 5,
                excluded_apps: vec!["com.google.Chrome".into()],
                ..Default::default()
            },
            now,
            120,
        )
        .unwrap();
    assert!(filtered.results.iter().all(|h| h.id != id_b));
    assert!(store
        .get_by_id(id_b, now, 120, &["Chrome".into()])
        .unwrap()
        .is_none());
}

#[test]
fn delete_by_app_and_clear_all_and_range() {
    let dir = TempDir::new().unwrap();
    let store = DesktopContextStore::open(&dir.path().join("ctx.db")).unwrap();
    let now = 1_700_000_000_000i64;

    store
        .insert_or_dedup(
            &sample_snap(now - 50_000, "com.a", "AppA", "t1", "w1", "alpha"),
            120,
        )
        .unwrap();
    store
        .insert_or_dedup(
            &sample_snap(now - 40_000, "com.b", "AppB", "t2", "w2", "beta"),
            120,
        )
        .unwrap();
    store
        .insert_or_dedup(
            &sample_snap(now - 10_000, "com.c", "AppC", "t3", "w3", "gamma"),
            120,
        )
        .unwrap();

    assert_eq!(store.delete_by_app("com.b").unwrap(), 1);
    assert_eq!(store.count().unwrap(), 2);

    assert_eq!(store.delete_range(now - 60_000, now - 45_000).unwrap(), 1);
    assert_eq!(store.count().unwrap(), 1);

    assert_eq!(store.clear_all().unwrap(), 1);
    assert_eq!(store.count().unwrap(), 0);
}
