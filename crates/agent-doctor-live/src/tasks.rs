//! Tools that let the voice model hand work to the desktop agent.
//!
//! The voice model only passes the person's words on. The agent does the work,
//! so every call answers at once and the talk never waits for the job.

use serde_json::{json, Value};

pub const TOOL_START: &str = "start_task";
/// Direct voice handoff: starts a job when idle, or steers the running one.
pub const TOOL_SPEAK: &str = "speak_task";
pub const TOOL_CHANGE: &str = "change_task";

/// Speech recognition often inserts spaces between Chinese words. Keep the
/// person's sentence readable before it is handed to the desktop agent.
pub fn tidy_spoken_request(text: &str) -> String {
    let chars: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let mut out = String::new();
    for (index, ch) in chars.iter().copied().enumerate() {
        if ch == ' ' {
            let prev = out.chars().last();
            let next = chars.get(index + 1).copied();
            if prev.is_some_and(is_cjk) && next.is_some_and(is_cjk) {
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn is_cjk(ch: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&ch)
}
pub const TOOL_STOP: &str = "stop_task";
pub const TOOL_CHECK: &str = "check_task";

/// Added to the voice model's instructions when the tools are attached.
pub const INSTRUCTIONS_ZH: &str = "你自己不能操作电脑、文件和网页，也查不了最新消息；这些事由电脑上的助手做，你用工具转交。\
要做事就调用 start_task，用对方的原话说清楚要什么。\
事情在做的时候，对方改主意或补充要求，就调用 change_task；要停下，就调用 stop_task；问进度或结果，就先调用 check_task 再回答。\
工具回来只表示已经转交，不表示做完了，不要说已经做好。做完时电脑会自己说一声。\
转交后用一句话应一声，然后安静等对方说话。";

pub const INSTRUCTIONS_EN: &str =
    " You cannot touch the computer, files or web pages, or look up anything recent yourself. \
An assistant on this computer does that, and you pass requests on with tools. \
Call start_task to get something done, in the user's own words. \
While it runs, call change_task when the user changes their mind or adds to it, stop_task to stop, \
and check_task before you answer about progress or results. \
A tool result only means the request was passed on, never that the job is finished. \
The computer says so itself when it is done. \
After passing something on, acknowledge it in one short sentence and wait quietly.";

pub fn task_tools() -> Vec<Value> {
    let words = |name: &str, description: &str, field: &str| {
        json!({
            "type": "function",
            "name": name,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": { "request": { "type": "string", "description": field } },
                "required": ["request"],
            },
        })
    };
    let plain = |name: &str, description: &str| {
        json!({
            "type": "function",
            "name": name,
            "description": description,
            "parameters": { "type": "object", "properties": {} },
        })
    };
    vec![
        words(
            TOOL_START,
            "Ask the assistant on this computer to do something: use apps, files, web pages, or look something up. Returns at once; the work goes on in the background.",
            "What the user wants, in their own words and language, with every detail they gave.",
        ),
        words(
            TOOL_CHANGE,
            "Change or add to the job that is running now, without starting over.",
            "Only what changed, in the user's own words and language.",
        ),
        plain(TOOL_STOP, "Stop the job that is running now."),
        plain(
            TOOL_CHECK,
            "See how the current or last job is going, and its result.",
        ),
    ]
}

/// The person's words in a call. Some models send the arguments as one string.
pub fn request_text(arguments: &Value) -> String {
    let parsed = arguments
        .as_str()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    parsed
        .as_ref()
        .unwrap_or(arguments)
        .get("request")
        .and_then(Value::as_str)
        .or_else(|| arguments.as_str())
        .unwrap_or_default()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_vendors_send_the_tools_and_the_rules_for_them() {
        let doubao = crate::doubao::build_session_create(
            &crate::DoubaoConfig::new("k").with_task_tools(),
            None,
        );
        let gemini = crate::gemini::build_create_body(
            &crate::GeminiConfig::new("k", true).with_task_tools(),
        );
        for tools in [&doubao["session"]["tools"], &gemini["tools"]] {
            let names: Vec<_> = tools
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap())
                .collect();
            assert_eq!(names, [TOOL_START, TOOL_CHANGE, TOOL_STOP, TOOL_CHECK]);
        }
        assert!(doubao["session"]["instructions"]
            .as_str()
            .unwrap()
            .contains(TOOL_CHANGE));
        assert!(gemini["system_instruction"]
            .as_str()
            .unwrap()
            .contains(TOOL_CHANGE));
    }

    #[test]
    fn request_text_reads_every_shape_a_model_sends() {
        assert_eq!(request_text(&json!({"request": " 改成明天 "})), "改成明天");
        assert_eq!(
            request_text(&json!("{\"request\":\"改成明天\"}")),
            "改成明天"
        );
        assert_eq!(request_text(&json!("改成明天")), "改成明天");
        assert_eq!(request_text(&json!({})), "");
    }
}
