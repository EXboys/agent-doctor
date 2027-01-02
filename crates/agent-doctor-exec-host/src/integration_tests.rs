#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    use tempfile::tempdir;

    use crate::client::ExecHostClient;
    use crate::discovery::{fresh_discovery, write_discovery};
    use crate::protocol::methods;
    use crate::server::run_server;
    use crate::store::TurnEventStore;

    fn spawn_test_host() -> (u16, String, tempfile::TempDir, thread::JoinHandle<()>) {
        let dir = tempdir().unwrap();
        std::env::set_var("AGENT_DOCTOR_CONFIG_DIR", dir.path());
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let disc = fresh_discovery(port);
        write_discovery(&disc).unwrap();
        let db = dir.path().join("turns.db");
        let auth = disc.token.clone();
        let handle = thread::spawn(move || {
            let _ = run_server(port, &auth, &db);
        });
        for _ in 0..80 {
            if crate::discovery::probe_port(port) {
                return (port, disc.token, dir, handle);
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("exec host did not start");
    }

    #[test]
    fn disconnect_reconnect_replays_missed_events_without_duplicates() {
        let _guard = crate::test_env_lock();
        let (port, token, dir, server) = spawn_test_host();
        let db = dir.path().join("turns.db");
        let store = TurnEventStore::open(&db).unwrap();
        store
            .upsert_run("chat-1", "turn-1", "codex", "running", 1)
            .unwrap();
        for idx in 1..=5 {
            store
                .append_event(
                    "chat-1",
                    "turn-1",
                    None,
                    &serde_json::json!({ "type": "delta", "text": format!("chunk-{idx}") }),
                    idx,
                )
                .unwrap();
        }

        let disc = crate::discovery::ExecHostDiscovery {
            pid: std::process::id(),
            port,
            token,
            started_at_ms: 1,
        };
        let mut admin = ExecHostClient::connect(&disc).unwrap();
        let steer = admin
            .call(
                methods::STEER_TURN,
                serde_json::json!({
                    "client_run_id": "missing-chat",
                    "text": "redirect",
                }),
            )
            .unwrap();
        let steer_receipt: agent_doctor_prompt::SteerReceipt =
            serde_json::from_value(steer.get("receipt").cloned().unwrap()).unwrap();
        assert_eq!(
            steer_receipt.status,
            agent_doctor_prompt::SteerStatus::Unsupported
        );
        assert_eq!(steer_receipt.reason.as_deref(), Some("no_active_run"));
        drop(admin);

        let mut first = ExecHostClient::connect(&disc).unwrap();
        let mut seen = Vec::new();
        let _ = first.call_with_push(
            methods::SUBSCRIBE_TURN,
            serde_json::json!({
                "client_run_id": "chat-1",
                "turn_id": "turn-1",
                "after_seq": 0
            }),
            |push| {
                if let Some(seq) = push.payload.get("seq").and_then(|v| v.as_u64()) {
                    seen.push(seq);
                }
            },
        );
        assert_eq!(seen, vec![1, 2, 3, 4, 5]);
        drop(first);

        let mut second = ExecHostClient::connect(&disc).unwrap();
        let mut tail = Vec::new();
        let _ = second.call_with_push(
            methods::SUBSCRIBE_TURN,
            serde_json::json!({
                "client_run_id": "chat-1",
                "turn_id": "turn-1",
                "after_seq": 3
            }),
            |push| {
                if let Some(seq) = push.payload.get("seq").and_then(|v| v.as_u64()) {
                    tail.push(seq);
                }
            },
        );
        assert_eq!(tail, vec![4, 5]);
        drop(second);
        drop(server);
        std::env::remove_var("AGENT_DOCTOR_CONFIG_DIR");
    }
}
