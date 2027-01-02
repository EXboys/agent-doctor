use std::fs;
use std::path::Path;

use crate::tray::format_tray_tooltip;

fn is_command_ident_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'
}

fn command_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'"' {
                end += 1;
            }
            let token = &text[start..end];
            if token.ends_with("_command") && token.chars().all(is_command_ident_char) {
                names.push(token.to_string());
            }
            i = end + 1;
            continue;
        }
        i += 1;
    }
    names.sort();
    names.dedup();
    names
}

fn handler_idents(lib_rs: &str) -> Vec<String> {
    let start = lib_rs
        .find("tauri::generate_handler!")
        .expect("generate_handler");
    let rest = &lib_rs[start..];
    let end = rest.find("])").expect("handler list end");
    let mut names: Vec<String> = rest[..end]
        .split(|c: char| !is_command_ident_char(c))
        .filter(|token| token.ends_with("_command"))
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn open_path_only_allows_documents_and_folders() {
    use crate::is_document_path;
    use std::path::PathBuf;
    let ok = [
        "guide.md",
        "config.json",
        "install-hermes-2026.log",
        "screenshot.png",
        "settings.yaml",
        "profile.env",
        ".env",
    ]
    .iter()
    .map(PathBuf::from)
    .collect::<Vec<_>>();
    let refused = [
        "Hermes.app",
        "setup.sh",
        "run.cmd",
        "script.ps1",
        "installer.exe",
        "archive.zip",
        "note.txt.app",
    ]
    .iter()
    .map(PathBuf::from)
    .collect::<Vec<_>>();
    for path in ok {
        assert!(is_document_path(&path), "expected {path:?} to open");
    }
    for path in refused {
        assert!(!is_document_path(&path), "expected {path:?} to be refused");
    }
}

fn read_ipc_sources(frontend: &Path) -> String {
    let mut combined = fs::read_to_string(frontend.join("ipc.ts")).expect("ipc.ts");
    let ipc_dir = frontend.join("ipc");
    if ipc_dir.is_dir() {
        let mut files: Vec<_> = fs::read_dir(&ipc_dir)
            .expect("read src/ipc")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("ts"))
            .collect();
        files.sort();
        for file in files {
            combined.push('\n');
            combined.push_str(&fs::read_to_string(&file).expect("read src/ipc/*.ts"));
        }
    }
    combined
}

#[test]
fn ipc_contract_matches_registered_commands() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib_rs = fs::read_to_string(manifest.join("src/lib.rs")).expect("lib.rs");
    let frontend = manifest.join("../src");
    let ipc = read_ipc_sources(&frontend);
    let registered = handler_idents(&lib_rs);
    let declared = command_names(&ipc);
    assert_eq!(
        declared, registered,
        "desktop/src/ipc.ts and desktop/src/ipc/*.ts must name every Tauri command and no others"
    );

    let mut stray = Vec::new();
    visit_ts(&frontend, &frontend, &mut stray);
    assert!(
        stray.is_empty(),
        "command names belong in ipc.ts or src/ipc/*.ts, found {stray:?}"
    );
}

fn ts_object_field_names(ipc_ts: &str, type_name: &str) -> Vec<String> {
    let needles = [
        format!("export interface {type_name} {{"),
        format!("export type {type_name} = {{"),
    ];
    let start = needles
        .iter()
        .find_map(|needle| ipc_ts.find(needle).map(|pos| pos + needle.len()))
        .unwrap_or_else(|| panic!("missing TS declaration for {type_name} in desktop/src/ipc.ts"));
    let rest = &ipc_ts[start..];
    let end = rest
        .find("\n}")
        .unwrap_or_else(|| panic!("unterminated TS block for {type_name}"));
    let mut fields = Vec::new();
    for line in rest[..end].lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('*') {
            continue;
        }
        if let Some(colon) = trimmed.find(':') {
            let raw_key = trimmed[..colon].trim().trim_end_matches('?').trim();
            if !raw_key.is_empty()
                && raw_key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                fields.push(raw_key.to_string());
            }
        }
    }
    fields.sort();
    fields
}

fn json_object_keys(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .expect("expected serialized JSON object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

#[test]
fn ipc_serde_payload_contracts_match_typescript() {
    use agent_doctor_core::proactive::{
        BrainConfig, ChangeSignal, DispatchDecision, DispatchLedgerEntry, DispatchOutcome,
        DispatchPermission, DispatchRequest, ProactiveLocalState, ScheduleBindingRecord,
        SpecialistSlot, TaskKind,
    };
    use std::collections::BTreeMap;

    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ipc = read_ipc_sources(&manifest.join("../src"));

    let slot = SpecialistSlot {
        id: "coding-slot".into(),
        label: "写代码".into(),
        kinds: vec![TaskKind::Coding],
        runtime: "claude-code".into(),
        model: Some("sonnet".into()),
        fallback_runtime: Some("doctor".into()),
        enabled: true,
    };
    let brain = BrainConfig {
        brain_runtime: "doctor".into(),
        brain_model: Some("gpt-5".into()),
        default_worker_runtime: Some("claude-code".into()),
        specialists: vec![slot.clone()],
        remember_outcomes: true,
    };
    let req = DispatchRequest {
        task_id: "t-1".into(),
        title: "check".into(),
        kind: TaskKind::Coding,
        prompt: "run tests".into(),
        project_path: Some("/tmp/demo".into()),
        workspace_name: Some("demo".into()),
        preferred_runtime: Some("claude-code".into()),
        permission: DispatchPermission::ConfirmWrite,
        context_notes: vec!["note".into()],
        browser_tools_enabled: false,
        computer_use_enabled: false,
    };
    let decision = DispatchDecision {
        runtime: "claude-code".into(),
        model: Some("sonnet".into()),
        slot_id: Some("coding-slot".into()),
        fell_back: false,
        reason: "specialist".into(),
    };
    let outcome = DispatchOutcome {
        task_id: "t-1".into(),
        title: "check".into(),
        decision: decision.clone(),
        succeeded: true,
        summary: "ok".into(),
        error: Some("none".into()),
        memory_entry_written: true,
    };
    let signal = ChangeSignal {
        changed: true,
        fingerprint: "abc".into(),
        reason: "mtime".into(),
        delta_summary: "1 file".into(),
    };

    let ledger_entry = DispatchLedgerEntry {
        session_id: "sess-1".into(),
        task_kind: TaskKind::Coding,
        runtime: "claude-code".into(),
        slot_id: Some("coding-slot".into()),
        role_label: Some("写代码".into()),
        reason: "specialist".into(),
        fell_back: false,
        decided_at_ms: 1_700_000_000_000,
    };
    let binding_record = ScheduleBindingRecord {
        project_name: "demo".into(),
        runtime: "claude-code".into(),
    };
    let mut bindings_map = BTreeMap::new();
    bindings_map.insert("job-1".into(), binding_record.clone());
    let local_state = ProactiveLocalState {
        dispatch_ledger: vec![ledger_entry.clone()],
        schedule_bindings: bindings_map,
    };

    let pairs: [(&str, serde_json::Value); 9] = [
        (
            "ProactiveGateSignal",
            serde_json::to_value(&signal).unwrap(),
        ),
        ("SpecialistSlot", serde_json::to_value(&slot).unwrap()),
        ("BrainConfig", serde_json::to_value(&brain).unwrap()),
        ("DispatchRequest", serde_json::to_value(&req).unwrap()),
        ("DispatchDecision", serde_json::to_value(&decision).unwrap()),
        ("DispatchOutcome", serde_json::to_value(&outcome).unwrap()),
        (
            "DispatchLedgerEntry",
            serde_json::to_value(&ledger_entry).unwrap(),
        ),
        (
            "ScheduleBindingRecord",
            serde_json::to_value(&binding_record).unwrap(),
        ),
        (
            "ProactiveLocalState",
            serde_json::to_value(&local_state).unwrap(),
        ),
    ];

    for (ts_name, json_val) in pairs {
        assert_eq!(
            json_object_keys(&json_val),
            ts_object_field_names(&ipc, ts_name),
            "Rust serde JSON keys for {ts_name} drifted from desktop/src/ipc.ts"
        );
    }
}

fn visit_ts(frontend_root: &Path, dir: &Path, stray: &mut Vec<String>) {
    let ipc_dir = frontend_root.join("ipc");
    let ipc_barrel = frontend_root.join("ipc.ts");
    let entries = fs::read_dir(dir).expect("read frontend");
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path == ipc_dir {
                continue;
            }
            visit_ts(frontend_root, &path, stray);
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("ts") {
            continue;
        }
        if path == ipc_barrel {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read ts");
        let found = command_names(&text);
        if !found.is_empty() {
            stray.push(format!("{}: {}", path.display(), found.join(", ")));
        }
    }
}

#[test]
fn tooltip_shows_busy_over_status() {
    assert_eq!(
        format_tray_tooltip(
            Some((2, 4)),
            Some("demo"),
            "personal",
            Some("Doctor…"),
            false
        ),
        "Agent Doctor · Busy · Doctor…"
    );
}

#[test]
fn tooltip_compact_status_ok_partial_attention() {
    assert_eq!(
        format_tray_tooltip(Some((4, 4)), Some("demo"), "team", None, false),
        "Agent Doctor · OK 4/4 · ws:demo · team"
    );
    assert_eq!(
        format_tray_tooltip(Some((1, 4)), None, "personal", None, false),
        "Agent Doctor · Partial 1/4 · ws:— · personal"
    );
    assert_eq!(
        format_tray_tooltip(Some((0, 4)), Some("x"), "unset", None, false),
        "Agent Doctor · Attention · ws:x · unset"
    );
    assert_eq!(
        format_tray_tooltip(None, None, "personal", None, false),
        "Agent Doctor · Health — · ws:— · personal"
    );
}

#[test]
fn tooltip_uses_chinese_when_locale_is_zh() {
    assert_eq!(
        format_tray_tooltip(
            Some((2, 4)),
            Some("demo"),
            "personal",
            Some("正在诊断…"),
            true
        ),
        "Agent Doctor · 忙碌 · 正在诊断…"
    );
    assert_eq!(
        format_tray_tooltip(Some((4, 4)), Some("demo"), "team", None, true),
        "Agent Doctor · 正常 4/4 · 项目:demo · 团队"
    );
    assert_eq!(
        format_tray_tooltip(Some((1, 4)), None, "personal", None, true),
        "Agent Doctor · 部分 1/4 · 项目:— · 个人"
    );
    assert_eq!(
        format_tray_tooltip(Some((0, 4)), Some("x"), "unset", None, true),
        "Agent Doctor · 需要处理 · 项目:x · 未设置"
    );
    assert_eq!(
        format_tray_tooltip(None, None, "personal", None, true),
        "Agent Doctor · 还没检查 · 项目:— · 个人"
    );
}
