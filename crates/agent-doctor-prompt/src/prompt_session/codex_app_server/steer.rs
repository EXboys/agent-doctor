//! Codex app-server `turn/steer` protocol wiring.
//!
//! Tracks the active Codex `turnId` from `turn/started` notifications and routes
//! JSON-RPC responses for `turn/steer` back to waiting callers without polluting
//! the turn's error stream.

use serde_json::{json, Value};

use crate::prompt_session::control::PromptSessionControl;

use super::PumpState;

/// Text first, then each picture as `localImage` (Codex reads and encodes the file).
pub(crate) fn turn_input(prompt: &str, images: &[String]) -> Value {
    let mut input = vec![json!({ "type": "text", "text": prompt })];
    input.extend(
        images
            .iter()
            .map(|path| json!({ "type": "localImage", "path": path })),
    );
    Value::Array(input)
}

/// Build a Codex app-server v2 `turn/steer` JSON-RPC request.
pub(crate) fn turn_steer_request(
    rpc_id: u64,
    thread_id: &str,
    expected_turn_id: &str,
    text: &str,
) -> Value {
    json!({
        "method": "turn/steer",
        "id": rpc_id,
        "params": {
            "threadId": thread_id,
            "expectedTurnId": expected_turn_id,
            "input": [{ "type": "text", "text": text }]
        }
    })
}

/// Extract Codex's active turn id from a `turn/started` notification payload.
pub(crate) fn notification_turn_id(params: Option<&Value>) -> Option<String> {
    let params = params?;
    params
        .pointer("/turn/id")
        .or_else(|| params.get("turnId"))
        .or_else(|| params.get("turn_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// Update the steer channel on `turn/started` and `turn/completed` notifications.
pub(crate) fn handle_notification_steer(
    method: &str,
    params: Option<&Value>,
    control: &PromptSessionControl,
    state: &PumpState,
) {
    match method {
        "turn/started" => {
            if let (Some(thread_id), Some(turn_id)) =
                (state.thread_id.as_deref(), notification_turn_id(params))
            {
                control.set_codex_active_turn(thread_id.to_string(), turn_id);
            }
        }
        "turn/completed" | "turn/finished" => {
            control.close_codex_steer("turn_completed");
        }
        _ => {}
    }
}

/// Route a JSON-RPC response matching an in-flight `turn/steer` request.
/// Returns `true` when consumed so normal turn error handling ignores it.
pub(crate) fn handle_steer_rpc_response(
    control: &PromptSessionControl,
    id_num: Option<u64>,
    value: &Value,
) -> bool {
    let Some(rpc_id) = id_num else {
        return false;
    };
    if let Some(err) = value.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("codex turn/steer rejected")
            .to_string();
        return control.resolve_codex_steer_rpc(rpc_id, Err(msg));
    }
    let turn_id = value
        .pointer("/result/turnId")
        .or_else(|| value.pointer("/result/turn_id"))
        .or_else(|| value.pointer("/result/turn/id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    control.resolve_codex_steer_rpc(rpc_id, Ok(turn_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt_session::SteerStatus;

    #[test]
    fn turn_steer_request_matches_codex_v2_schema() {
        let req = turn_steer_request(77, "thr_abc", "turn_1", "focus on tests");
        assert_eq!(req["method"], "turn/steer");
        assert_eq!(req["id"], 77);
        assert_eq!(req["params"]["threadId"], "thr_abc");
        assert_eq!(req["params"]["expectedTurnId"], "turn_1");
        assert_eq!(
            req["params"]["input"],
            json!([{ "type": "text", "text": "focus on tests" }])
        );
    }

    #[test]
    fn notification_turn_id_extracts_nested_and_flat_shapes() {
        assert_eq!(
            notification_turn_id(Some(&json!({"turn": {"id": "turn_9"}}))).as_deref(),
            Some("turn_9")
        );
        assert_eq!(
            notification_turn_id(Some(&json!({"turnId": "turn_10"}))).as_deref(),
            Some("turn_10")
        );
        assert_eq!(notification_turn_id(Some(&json!({}))), None);
    }

    #[test]
    fn steer_rpc_error_response_is_consumed_without_polluting_turn() {
        let control = PromptSessionControl::new();
        control.open_codex_steer();
        control.set_codex_active_turn("thr_1".into(), "turn_1".into());
        // Unrelated RPC id is not consumed.
        assert!(!handle_steer_rpc_response(
            &control,
            Some(999),
            &json!({"id": 999, "error": {"message": "other"}})
        ));
        // No stdin attached -> returns unsupported cleanly.
        let receipt = control.steer_turn("change plan");
        assert_eq!(receipt.status, SteerStatus::Unsupported);
    }

    #[test]
    fn codex_turn_steer_roundtrips_over_json_rpc_pipe() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        use std::thread;

        let script = r#"
import json, sys
for raw in sys.stdin:
    msg = json.loads(raw)
    if msg.get('method') == 'turn/steer':
        p = msg['params']
        if p.get('input', [{}])[0].get('text') == 'reject-me':
            print(json.dumps({'id': msg['id'], 'error': {'message': 'turn cannot steer'}}), flush=True)
        else:
            assert p['threadId'] == 'thr_live'
            assert p['expectedTurnId'] == 'turn_live'
            print(json.dumps({'id': msg['id'], 'result': {'turnId': 'turn_live'}}), flush=True)
"#;
        let mut child = Command::new("python3")
            .arg("-c")
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn python3 fake codex");
        let control = PromptSessionControl::new();
        control.attach_stdin(child.stdin.take().unwrap());
        control.open_codex_steer();
        control.set_codex_active_turn("thr_live".into(), "turn_live".into());

        let stdout = child.stdout.take().unwrap();
        let control_reader = control.clone();
        let reader = thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(val) = serde_json::from_str::<Value>(&line) {
                    let id = val.get("id").and_then(Value::as_u64);
                    handle_steer_rpc_response(&control_reader, id, &val);
                }
            }
        });

        let ok = control.steer_turn("focus on unit tests");
        assert_eq!(ok.status, SteerStatus::Accepted);
        assert_eq!(ok.turn_id.as_deref(), Some("turn_live"));

        let rej = control.steer_turn("reject-me");
        assert_eq!(rej.status, SteerStatus::Unsupported);
        assert_eq!(rej.reason.as_deref(), Some("turn cannot steer"));

        control.close();
        let _ = reader.join();
        let _ = child.wait();
    }
}
