use super::*;

fn call(kind: RepairToolKind, path: Option<&str>) -> RepairToolCall {
    RepairToolCall {
        kind,
        path: path.map(str::to_string),
        content: None,
        old_string: None,
        new_string: None,
        key_path: None,
        value: None,
        pattern: None,
        command: None,
        browser: None,
        computer: None,
    }
}

#[test]
fn goal_and_constraints_come_from_the_persons_words_only() {
    let prompt = "Response style: answer directly. Do not list the directory.\n\nConversation so far:\n\nUser: 你好\n\nAssistant: 你好\n\nUser: 把报表导出到 /tmp/r.csv，不要删除原始文件，只保留 2026-12 的数据\n\nAssistant:";
    let memory = TaskWorkingMemory::from_prompt(prompt);
    assert_eq!(
        memory.goal,
        "把报表导出到 /tmp/r.csv，不要删除原始文件，只保留 2026-12 的数据"
    );
    assert!(memory
        .constraints
        .iter()
        .any(|c| c.contains("不要删除原始文件")));
    assert!(memory
        .constraints
        .iter()
        .any(|c| c.contains("只保留 2026-12")));
    assert!(!memory.constraints.iter().any(|c| c.contains("Do not list")));

    let turn =
        "Response style: be brief. Do not narrate.\n\nopen settings and never change the password";
    let memory = TaskWorkingMemory::from_prompt(turn);
    assert_eq!(memory.goal, "open settings and never change the password");
    assert_eq!(memory.constraints.len(), 1);
}

#[test]
fn receipts_record_verified_progress_artifacts_and_blockers() {
    let mut memory = TaskWorkingMemory::from_prompt("fix it");
    memory.record_receipt(
        "read_file",
        &call(RepairToolKind::Read, Some("/w/a.rs")),
        r#"{"success":true,"verified":true}"#,
    );
    assert!(memory.verified.is_empty(), "reads are not outcomes");
    memory.record_receipt(
        "edit_file",
        &call(RepairToolKind::SearchReplace, Some("/w/a.rs")),
        r#"{"success":false,"verified":false,"error":"old_string not found"}"#,
    );
    assert!(memory
        .last_blocker
        .as_deref()
        .unwrap()
        .contains("old_string not found"));
    memory.record_receipt(
        "edit_file",
        &call(RepairToolKind::SearchReplace, Some("/w/a.rs")),
        r#"{"success":true,"applied":true,"verified":true}"#,
    );
    assert_eq!(memory.verified, vec!["edit_file /w/a.rs"]);
    assert_eq!(memory.artifacts, vec!["/w/a.rs"]);
    assert!(memory.last_blocker.is_none());
    memory.record_receipt(
        "screen_click",
        &call(RepairToolKind::Screen, None),
        r#"{"success":true,"verified":false,"artifact":"微信","stuck":true}"#,
    );
    assert!(memory.last_blocker.as_deref().unwrap().contains("stuck"));
    assert_eq!(memory.step_count, 4);
}

#[test]
fn lists_and_lines_stay_bounded() {
    let mut memory = TaskWorkingMemory::from_prompt(&"很长".repeat(400));
    assert!(memory.goal.chars().count() <= GOAL_MAX_CHARS);
    for i in 0..20 {
        memory.record_receipt(
            "write_file",
            &call(RepairToolKind::WriteFile, Some(&format!("/w/f{i}.txt"))),
            r#"{"success":true,"verified":true}"#,
        );
    }
    assert_eq!(memory.verified.len(), MAX_VERIFIED);
    assert_eq!(memory.artifacts.len(), MAX_ARTIFACTS);
    assert!(memory.verified.last().unwrap().contains("f19"));
    assert!(memory.render(true).chars().count() < 2_000);
    let json = serde_json::to_string(&memory).unwrap();
    let back: TaskWorkingMemory = serde_json::from_str(&json).unwrap();
    assert_eq!(back, memory);
}

#[test]
fn compaction_shortens_old_tool_results_and_keeps_one_memory_sheet() {
    let mut memory = TaskWorkingMemory::from_prompt("整理文件，不要删除原件");
    memory.record_receipt(
        "write_file",
        &call(RepairToolKind::WriteFile, Some("/w/out.md")),
        r#"{"success":true,"verified":true}"#,
    );
    let mut messages = vec![json!({"role": "system", "content": "sys"})];
    for i in 0..4 {
        messages.push(
            json!({"role": "tool", "tool_call_id": format!("t{i}"), "content": "x".repeat(3_000)}),
        );
    }
    compact_with_memory(&mut messages, &memory, true);
    assert_eq!(messages.len(), 5, "short runs are untouched");
    assert_eq!(messages[1]["content"].as_str().unwrap().len(), 3_000);

    for i in 4..9 {
        messages.push(
            json!({"role": "tool", "tool_call_id": format!("t{i}"), "content": "y".repeat(3_000)}),
        );
    }
    compact_with_memory(&mut messages, &memory, true);
    compact_with_memory(&mut messages, &memory, true);
    let sheets = messages
        .iter()
        .filter(|m| {
            m["content"]
                .as_str()
                .is_some_and(|c| c.starts_with(MEMORY_MARK))
        })
        .count();
    assert_eq!(sheets, 1);
    let old = messages[1]["content"].as_str().unwrap();
    assert!(old.chars().count() < 1_000, "old tool result shortened");
    let recent = messages[messages.len() - 2]["content"].as_str().unwrap();
    assert_eq!(recent.len(), 3_000, "recent tool results stay verbatim");
    let sheet = messages.last().unwrap()["content"].as_str().unwrap();
    assert!(sheet.contains("不要删除原件"));
    assert!(sheet.contains("/w/out.md"));
}
