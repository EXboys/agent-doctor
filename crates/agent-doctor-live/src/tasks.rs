//! Tools that let the voice model hand work to the desktop agent.
//!
//! The voice model only passes the person's words on. The agent does the work,
//! so every call answers at once and the talk never waits for the job.

use serde_json::{json, Value};

pub const TOOL_START: &str = "start_task";
/// Direct voice handoff: starts a job when idle, or steers the running one.
/// While a job runs, this can change or restart it. It must only carry explicit
/// changes, additions or corrections; progress questions must use check_task.
/// The desktop also answers pure progress questions here as a read-only check.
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
要做事就调用 start_task，用对方的原话说清楚要什么。每个独立的新任务会开一个新会话；只有对方明确针对刚才的结果追问、补充或继续操作时，才给 start_task 传 continue_current=true。\
事情在做的时候，只有对方明确要改需求、补充新要求或纠正方向，才调用 change_task；要停下，就调用 stop_task。\
只要对方问进度、状态、做完了没有、卡住了吗或结果出来没（例如“进度怎么样”“到哪一步了”“还要多久”“is it done?”），必须调用 check_task 再回答。\
change_task 和 speak_task 会修改、甚至中断并重启正在后台运行的任务，绝不能用来询问进度或催问状态。\
工具回来只表示已经转交，不表示做完了，不要说已经做好。做完时电脑会自己说一声。\
转交后用一句话应一声，然后安静等对方说话。";

pub const INSTRUCTIONS_EN: &str =
    " You cannot touch the computer, files or web pages, or look up anything recent yourself. \
An assistant on this computer does that, and you pass requests on with tools. \
Call start_task to get something done, in the user's own words. \
Each independent new task starts a new chat. Set continue_current to true only when the user explicitly follows up on the previous result, adds to it, or continues that operation. \
While it runs, call stop_task to stop. \
Call change_task only when the user explicitly changes the requirements, adds a new requirement or corrects the direction. \
Whenever the user asks about progress or status, whether it is done, whether it is stuck, or whether the result is ready \
(for example \"好了吗？\", \"卡住了吗？\", \"how is it going?\", \"any update?\"), you must call check_task before answering. \
change_task and the direct handoff speak_task modify, and may interrupt and restart, the running background job; \
never use either to ask about progress or to press for status. While a job runs, use them only for the explicit changes above. \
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
    let mut start = words(
        TOOL_START,
        "Ask the assistant on this computer to do something: use apps, files, web pages, or look something up. Returns at once; the work goes on in the background. Each independent new task starts a new chat by default, even if another chat is working. Set continue_current to true only when the user explicitly follows up on the previous result, adds to it, or continues that operation. To change a job that is still running, use change_task. For questions about the progress or status of an existing job, use check_task instead.",
        "What the user wants, in their own words and language, with every detail they gave.",
    );
    start["parameters"]["properties"]["continue_current"] = json!({
        "type": "boolean",
        "default": false,
        "description": "Continue the current chat. Set to true only when the user explicitly follows up on the previous result, adds to it, or continues that operation. For every independent new task, omit this or set it to false to start a new chat."
    });
    vec![
        start,
        words(
            TOOL_CHANGE,
            "Change or add to the job that is running now. Use only when the user explicitly changes the requirements, adds a new requirement, or corrects the direction. This can modify or even interrupt and restart the running background job. Never use it to ask about progress or to hurry the job. If the user asks about progress or status, whether it is done, whether it is stuck, or whether the result is ready (for example \"做好了吗\", \"到哪一步了\", \"is it done?\", \"any update?\"), you must use check_task.",
            "Only the explicit change, addition or correction, in the user's own words and language. Not a progress or status question; those belong to check_task.",
        ),
        plain(TOOL_STOP, "Stop the job that is running now."),
        plain(
            TOOL_CHECK,
            "Read-only check of the current or last job and its result; it does not change or interrupt the job. You must call this whenever the user asks about progress or status, whether the job is done, whether it is stuck, how much longer it will take, or whether the result is ready. Examples: \"进度怎么样\", \"做完了吗\", \"卡住了吗\", \"结果出来没\", \"how is it going?\", \"is it done?\", \"any update?\".",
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

/// Only an explicit boolean true continues the current chat.
pub fn continue_current(arguments: &Value) -> bool {
    let parsed = arguments
        .as_str()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    parsed
        .as_ref()
        .unwrap_or(arguments)
        .get("continue_current")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_task_offers_an_optional_continuation() {
        let tools = task_tools();
        for tool in &tools {
            let flag = tool["parameters"]["properties"].get("continue_current");
            if tool["name"] == TOOL_START {
                let flag = flag.unwrap();
                assert_eq!(flag["type"], "boolean");
                assert_eq!(flag["default"], false);
                assert_eq!(tool["parameters"]["required"], json!(["request"]));
                let description = tool["description"].as_str().unwrap();
                assert!(description.contains("independent new task"));
                assert!(description.contains("continue_current"));
            } else {
                assert!(flag.is_none());
            }
        }
        assert!(INSTRUCTIONS_ZH.contains("continue_current=true"));
        assert!(INSTRUCTIONS_EN.contains("continue_current"));
    }

    #[test]
    fn continuation_requires_an_explicit_true() {
        assert!(continue_current(
            &json!({"request": "把结果发给我", "continue_current": true})
        ));
        assert!(continue_current(&json!(
            "{\"request\":\"继续\",\"continue_current\":true}"
        )));
        for arguments in [
            json!({"request": "打开计算器"}),
            json!({"request": "继续", "continue_current": false}),
            json!({"request": "继续", "continue_current": "true"}),
            json!({"request": "继续", "continue_current": null}),
            json!("打开计算器"),
            json!(null),
        ] {
            assert!(!continue_current(&arguments), "{arguments}");
        }
    }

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
    fn progress_questions_are_routed_to_read_only_checks() {
        let tools = task_tools();
        let description = |name: &str| {
            tools
                .iter()
                .find(|tool| tool["name"] == name)
                .and_then(|tool| tool["description"].as_str())
                .unwrap()
        };
        let check = description(TOOL_CHECK);
        assert!(check.contains("Read-only"));
        assert!(check.contains("must call this"));
        for example in ["进度怎么样", "卡住了吗", "how is it going?", "is it done?"] {
            assert!(check.contains(example), "{example}");
        }
        let change = description(TOOL_CHANGE);
        assert!(change.contains("explicitly changes"));
        assert!(change.contains("interrupt and restart"));
        assert!(change.contains("Never use it"));
        assert!(change.contains(TOOL_CHECK));

        let doubao = crate::doubao::build_session_create(
            &crate::DoubaoConfig::new("k").with_task_tools(),
            None,
        );
        let gemini = crate::gemini::build_create_body(
            &crate::GeminiConfig::new("k", true).with_task_tools(),
        );
        let zh = doubao["session"]["instructions"].as_str().unwrap();
        let en = gemini["system_instruction"].as_str().unwrap();
        assert!(zh.contains("必须调用 check_task"));
        assert!(zh.contains("绝不能用来询问进度"));
        assert!(en.contains("you must call check_task"));
        assert!(en.contains("never use either to ask about progress"));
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
