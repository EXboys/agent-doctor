use std::sync::Arc;
use std::thread;

use super::prompt::start_turn_worker;
use super::socket::HostSocket;
use super::subscribe::{record_answer, subscribe_turn_worker};
use super::HostState;
use crate::protocol::{methods, HostHello, HostRequest, HostResponse};

pub fn dispatch_text(
    socket: &HostSocket,
    text: &str,
    state: Arc<HostState>,
) -> Result<(), anyhow::Error> {
    let req: HostRequest = match serde_json::from_str(text) {
        Ok(req) => req,
        Err(_) => {
            let _ = socket.send_response(&HostResponse {
                id: String::new(),
                ok: false,
                result: None,
                error: Some("bad request".into()),
            });
            return Ok(());
        }
    };
    if req.method != methods::HELLO && !auth_ok(&state, req.auth.as_deref()) {
        let _ = socket.send_response(&HostResponse {
            id: req.id,
            ok: false,
            result: None,
            error: Some("unauthorized".into()),
        });
        return Ok(());
    }

    match req.method.as_str() {
        methods::PING => {
            let _ = socket.send_response(&HostResponse {
                id: req.id,
                ok: true,
                result: Some(serde_json::json!({ "pong": true })),
                error: None,
            });
        }
        methods::HELLO => {
            let hello = HostHello {
                version: env!("CARGO_PKG_VERSION").into(),
                daemon_port: crate::discovery::default_port(),
            };
            let _ = socket.send_response(&HostResponse {
                id: req.id,
                ok: true,
                result: serde_json::to_value(hello).ok(),
                error: None,
            });
        }
        methods::LIST_ACTIVE_TURNS => {
            let rows = state.store.list_active()?;
            let _ = socket.send_response(&HostResponse {
                id: req.id,
                ok: true,
                result: Some(serde_json::json!({ "turns": rows })),
                error: None,
            });
        }
        methods::START_TURN => {
            let socket = socket.clone();
            let state = state.clone();
            let req_id = req.id.clone();
            let params = req.params.clone();
            thread::spawn(move || start_turn_worker(socket, state, req_id, params));
        }
        methods::SUBSCRIBE_TURN => {
            let socket = socket.clone();
            let state = state.clone();
            let req_id = req.id.clone();
            let params = req.params.clone();
            thread::spawn(move || subscribe_turn_worker(socket, state, req_id, params));
        }
        methods::CANCEL_TURN => {
            let client_run_id = param_str(&req.params, "client_run_id").unwrap_or_default();
            let cancelled = state.runs.cancel(&client_run_id);
            let _ = socket.send_response(&HostResponse {
                id: req.id,
                ok: true,
                result: Some(serde_json::json!({ "cancelled": cancelled })),
                error: None,
            });
        }
        methods::STEER_TURN => {
            let client_run_id = param_str(&req.params, "client_run_id").unwrap_or_default();
            let turn_id = param_str(&req.params, "turn_id");
            let text = param_str(&req.params, "text").unwrap_or_default();
            let receipt = state
                .runs
                .steer_turn(&client_run_id, turn_id.as_deref(), &text);
            let _ = socket.send_response(&HostResponse {
                id: req.id,
                ok: true,
                result: Some(serde_json::json!({ "receipt": receipt })),
                error: None,
            });
        }
        methods::RESOLVE_PERMISSION => {
            let session_id = param_str(&req.params, "session_id").unwrap_or_default();
            let request_id = param_str(&req.params, "request_id").unwrap_or_default();
            let allow = req
                .params
                .get("allow")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let text = param_str(&req.params, "text");
            let updated = param_str(&req.params, "updated_permissions_json");
            let taken = state.runs.resolve_permission(
                &session_id,
                &request_id,
                allow,
                text.as_deref(),
                updated.as_deref(),
            );
            if let Some((client_run_id, turn_id)) = taken.as_ref() {
                // Most backends emit nothing here; keep the answer in the log
                // so a restarted UI does not ask again.
                let resolved = agent_doctor_prompt::PromptSessionEvent::PermissionResolved {
                    session_id,
                    request_id,
                    allowed: allow || text.is_some(),
                };
                record_answer(state.as_ref(), client_run_id, turn_id, &resolved);
            }
            let ok = taken.is_some();
            let _ = socket.send_response(&HostResponse {
                id: req.id,
                ok: true,
                result: Some(serde_json::json!({ "ok": ok })),
                error: None,
            });
        }
        other => {
            let _ = socket.send_response(&HostResponse {
                id: req.id,
                ok: false,
                result: None,
                error: Some(format!("unknown method {other}")),
            });
        }
    }
    Ok(())
}

fn auth_ok(state: &HostState, token: Option<&str>) -> bool {
    token.map(str::trim).filter(|s| !s.is_empty()) == Some(state.auth.as_str())
}

fn param_str(params: &serde_json::Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
