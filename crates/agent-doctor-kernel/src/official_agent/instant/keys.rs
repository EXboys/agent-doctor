use super::parse::strip_any_prefix;
use super::InstantAction;

pub(super) fn press(key: &str, zh_done: &str, en_done: &str) -> InstantAction {
    InstantAction::Press {
        key: key.to_string(),
        zh_done: zh_done.to_string(),
        en_done: en_done.to_string(),
    }
}

pub(super) fn parse_exact_shortcut(lower: &str) -> Option<InstantAction> {
    let action = match lower {
        // Switch tab (control+tab works on both macOS and Windows).
        "下一个标签页"
        | "下一个标签"
        | "下个标签页"
        | "下个标签"
        | "切到下一个标签页"
        | "切到下一个标签"
        | "切到下个标签页"
        | "切到下个标签"
        | "切换标签页"
        | "切换标签"
        | "切标签页"
        | "切标签"
        | "换个标签页"
        | "换个标签"
        | "next tab"
        | "switch tab"
        | "switch to next tab" => press(
            "control+tab",
            "已切换到下一个标签页。",
            "Switched to the next tab.",
        ),
        "上一个标签页"
        | "上一个标签"
        | "上个标签页"
        | "上个标签"
        | "切到上一个标签页"
        | "切到上一个标签"
        | "切到上个标签页"
        | "切到上个标签"
        | "previous tab"
        | "prev tab"
        | "switch to previous tab"
        | "switch to prev tab" => press(
            "control+shift+tab",
            "已切换到上一个标签页。",
            "Switched to the previous tab.",
        ),

        // Zoom (`command` maps to Ctrl on Windows in agent-doctor-computer).
        "放大" | "放大一点" | "放大点" | "页面放大" | "放大页面" | "网页放大" | "放大网页"
        | "放大视图" | "zoom in" | "zoom in a bit" | "zoom in a little" => {
            press("command+=", "已放大。", "Zoomed in.")
        }
        "缩小" | "缩小一点" | "缩小点" | "页面缩小" | "缩小页面" | "网页缩小" | "缩小网页"
        | "缩小视图" | "zoom out" | "zoom out a bit" | "zoom out a little" => {
            press("command+-", "已缩小。", "Zoomed out.")
        }
        "重置缩放" | "恢复缩放" | "恢复默认大小" | "恢复默认缩放" | "恢复原大小" | "reset zoom"
        | "actual size" | "zoom reset" => press("command+0", "已恢复默认大小。", "Reset zoom."),

        // Common safe shortcuts.
        "新建标签页" | "新建标签" | "新标签页" | "打开新标签页" | "打开新标签" | "开个新标签页"
        | "开个新标签" | "new tab" | "open new tab" | "open a new tab" => {
            press("command+t", "已新建标签页。", "Opened a new tab.")
        }
        "撤销" | "撤回" | "undo" => press("command+z", "已撤销。", "Undone."),
        "重做" | "取消撤销" | "redo" => press("command+shift+z", "已重做。", "Redone."),
        "复制" | "copy" => press("command+c", "已复制。", "Copied."),
        "全选" | "select all" => press("command+a", "已全选。", "Selected all."),
        "页内查找" | "页面查找" | "查找" | "find on page" => {
            press("command+f", "已打开查找。", "Opened find.")
        }
        "刷新页面" | "刷新网页" | "刷新" | "reload page" | "refresh page" | "reload"
        | "refresh" => press("command+r", "已刷新页面。", "Reloaded the page."),
        "返回上一页" | "后退" | "go back" | "back" => {
            press("command+[", "已返回上一页。", "Went back.")
        }
        "前进" | "go forward" | "forward" => press("command+]", "已前进。", "Went forward."),

        _ => return None,
    };
    Some(action)
}

pub(super) fn parse_explicit_press(lower: &str) -> Option<InstantAction> {
    let prefixes = ["按一下", "按下", "按", "press "];
    let rest = strip_any_prefix(lower, &prefixes)?.trim();
    if rest.is_empty() {
        return None;
    }

    // Handle trailing `+` in e.g. `command++` or `ctrl++`.
    let normalized_spec = if rest == "+" {
        "=".to_string()
    } else if let Some(prefix) = rest.strip_suffix("++") {
        format!("{prefix}+=")
    } else {
        rest.to_string()
    };

    let raw_parts: Vec<&str> = if normalized_spec.contains('+') {
        normalized_spec
            .split('+')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect()
    } else {
        normalized_spec.split_whitespace().collect()
    };

    if raw_parts.is_empty() || raw_parts.len() > 4 {
        return None;
    }

    let mut has_cmd = false;
    let mut has_ctrl = false;
    let mut has_opt = false;
    let mut has_shift = false;
    let mut main_key: Option<String> = None;

    for part in raw_parts {
        match part {
            "command" | "cmd" | "meta" | "⌘" => has_cmd = true,
            "control" | "ctrl" | "⌃" => has_ctrl = true,
            "option" | "opt" | "alt" | "⌥" => has_opt = true,
            "shift" | "⇧" => has_shift = true,
            other => {
                if main_key.is_some() {
                    return None;
                }
                let mapped = normalize_key_token(other)?;
                main_key = Some(mapped);
            }
        }
    }

    let key = main_key?;

    // Reject destructive or send-confirming chords so the LLM + confirmation gate handles them.
    if is_destructive_chord(&key, has_cmd, has_ctrl, has_opt) {
        return None;
    }

    let mut chord_parts = Vec::with_capacity(5);
    if has_cmd {
        chord_parts.push("command");
    }
    if has_ctrl {
        chord_parts.push("control");
    }
    if has_opt {
        chord_parts.push("option");
    }
    if has_shift {
        chord_parts.push("shift");
    }
    chord_parts.push(&key);
    let chord = chord_parts.join("+");

    Some(press(
        &chord,
        &format!("已按下 {chord}。"),
        &format!("Pressed {chord}."),
    ))
}

fn normalize_key_token(token: &str) -> Option<String> {
    let mapped = match token {
        "enter" | "return" | "回车" | "回车键" | "换行" => "enter",
        "escape" | "esc" | "退出键" => "escape",
        "tab" | "tab键" | "制表符" => "tab",
        "space" | "spacebar" | "空格" | "空格键" => "space",
        "backspace" | "bksp" | "bs" | "退格" | "退格键" => "backspace",
        "delete" | "del" | "删除" | "删除键" => "delete",
        "home" => "home",
        "end" => "end",
        "pageup" | "page_up" | "pgup" => "pageup",
        "pagedown" | "page_down" | "pgdn" => "pagedown",
        "up" | "上" | "上键" | "上箭头" | "向上键" => "up",
        "down" | "下" | "下键" | "下箭头" | "向下键" => "down",
        "left" | "左" | "左键" | "左箭头" | "向左键" => "left",
        "right" | "右" | "右键" | "右箭头" | "向右键" => "right",
        "=" | "equal" | "equals" | "plus" | "加号" | "等号" => "=",
        "-" | "minus" | "dash" | "减号" => "-",
        "[" | "lbracket" | "leftbracket" => "[",
        "]" | "rbracket" | "rightbracket" => "]",
        other
            if other.len() == 1
                && (other.as_bytes()[0].is_ascii_lowercase()
                    || other.as_bytes()[0].is_ascii_digit()) =>
        {
            other
        }
        _ => return None,
    };
    Some(mapped.to_string())
}

fn is_destructive_chord(key: &str, has_cmd: bool, has_ctrl: bool, has_opt: bool) -> bool {
    let cmd_or_ctrl = has_cmd || has_ctrl;
    if cmd_or_ctrl && matches!(key, "q" | "w" | "enter") {
        return true;
    }
    if (cmd_or_ctrl || has_opt) && matches!(key, "backspace" | "delete") {
        return true;
    }
    false
}
