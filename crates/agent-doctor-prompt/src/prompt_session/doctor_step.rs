//! Tool-step rows for the built-in doctor backend.

use super::super::tool_step::ToolStep;

pub(super) fn doctor_step(
    session_id: &str,
    call_id: &str,
    tool: &str,
    target: Option<&str>,
    status: &str,
) -> ToolStep {
    // Browser and screen tools render through the desktop's name-based alias
    // table (打开网页 / 看屏幕 …), which reads the target from `command`, not `path`.
    // The rest map to the desktop's native kinds so the collapsed trail reads
    // 查阅了哪些文件 / 搜索了几次 instead of a generic 其他 N 项.
    let (kind, command, path, query) = if tool == "bash" {
        (
            "terminal",
            target.unwrap_or_default().to_string(),
            String::new(),
            String::new(),
        )
    } else if tool.starts_with("browser_") || tool.starts_with("screen_") {
        (
            "other",
            target.unwrap_or_default().to_string(),
            String::new(),
            String::new(),
        )
    } else {
        let kind = match tool {
            "read_file" | "list_dir" => "read",
            "grep_files" => "search",
            "write_file" => "write",
            "edit_file" | "search_replace" | "patch_config" => "edit",
            _ => "other",
        };
        // The desktop reads a search target from `query`, a file target from `path`.
        let labeled = target.unwrap_or_default().to_string();
        let query = if kind == "search" {
            labeled.clone()
        } else {
            String::new()
        };
        let path = if kind == "search" {
            String::new()
        } else {
            labeled
        };
        (kind, String::new(), path, query)
    };
    ToolStep {
        id: format!("{session_id}-doctor-{call_id}"),
        kind: kind.to_string(),
        name: tool.to_string(),
        status: status.to_string(),
        title: String::new(),
        path,
        command,
        query,
        line_start: None,
        line_end: None,
        additions: 0,
        deletions: 0,
        added_lines: Vec::new(),
        deleted_lines: Vec::new(),
        output: String::new(),
        exit_code: None,
    }
}
