//! Blocking WebSocket client for the execution host.

use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use tungstenite::{client::client as ws_client, Message, WebSocket};

use crate::discovery::ExecHostDiscovery;
use crate::protocol::{methods, HostHello, HostPush, HostRequest, HostResponse};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub struct ExecHostClient {
    ws: WebSocket<TcpStream>,
    pub auth: String,
    pub port: u16,
}

impl ExecHostClient {
    pub fn connect(discovery: &ExecHostDiscovery) -> Result<Self> {
        let stream =
            TcpStream::connect(("127.0.0.1", discovery.port)).context("connect exec host")?;
        stream.set_read_timeout(None).ok();
        stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
        let (ws, _) = ws_client(format!("ws://127.0.0.1:{}/ws", discovery.port), stream)
            .context("exec host websocket handshake")?;
        let mut client = Self {
            ws,
            auth: discovery.token.clone(),
            port: discovery.port,
        };
        let hello = client.call(methods::HELLO, serde_json::json!({}))?;
        let _hello: HostHello = serde_json::from_value(hello).context("hello shape")?;
        Ok(client)
    }

    fn next_id() -> String {
        NEXT_ID.fetch_add(1, Ordering::SeqCst).to_string()
    }

    fn send_request(&mut self, req: &HostRequest) -> Result<()> {
        let body = serde_json::to_string(req)?;
        self.ws
            .send(Message::Text(body.into()))
            .context("send exec host request")?;
        Ok(())
    }

    fn wait_response(
        &mut self,
        id: &str,
        keepalive_ping: bool,
        mut on_push: impl FnMut(HostPush),
    ) -> Result<serde_json::Value> {
        loop {
            let msg = match self.ws.read() {
                Ok(msg) => msg,
                Err(tungstenite::Error::Io(err))
                    if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
                {
                    if keepalive_ping {
                        let hb = HostRequest {
                            id: "__hb__".into(),
                            method: methods::PING.into(),
                            params: serde_json::json!({}),
                            auth: Some(self.auth.clone()),
                        };
                        self.send_request(&hb)?;
                        continue;
                    }
                    bail!("exec host timed out");
                }
                Err(err) => return Err(err).context("read exec host response"),
            };
            match msg {
                Message::Text(text) => {
                    if let Ok(push) = serde_json::from_str::<HostPush>(&text) {
                        if push.kind == "push" {
                            on_push(push);
                            continue;
                        }
                    }
                    let response: HostResponse =
                        serde_json::from_str(&text).context("exec host response json")?;
                    if response.id != id {
                        continue;
                    }
                    if !response.ok {
                        bail!(
                            "{}",
                            response.error.unwrap_or_else(|| "exec host failed".into())
                        );
                    }
                    return Ok(response.result.unwrap_or(serde_json::Value::Null));
                }
                Message::Ping(data) => {
                    let _ = self.ws.send(Message::Pong(data));
                }
                Message::Close(_) => bail!("exec host closed"),
                Message::Binary(_) => bail!("unexpected binary frame"),
                Message::Pong(_) | Message::Frame(_) => {}
            }
        }
    }

    pub fn call(&mut self, method: &str, params: serde_json::Value) -> Result<serde_json::Value> {
        let _ = self
            .ws
            .get_mut()
            .set_read_timeout(Some(Duration::from_secs(15)));
        let id = Self::next_id();
        let req = HostRequest {
            id: id.clone(),
            method: method.to_string(),
            params,
            auth: Some(self.auth.clone()),
        };
        self.send_request(&req)?;
        self.wait_response(&id, false, |_| {})
    }

    pub fn call_with_push(
        &mut self,
        method: &str,
        params: serde_json::Value,
        on_push: impl FnMut(HostPush),
    ) -> Result<serde_json::Value> {
        let id = Self::next_id();
        let req = HostRequest {
            id: id.clone(),
            method: method.to_string(),
            params,
            auth: Some(self.auth.clone()),
        };
        let _ = self
            .ws
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(200)));
        self.send_request(&req)?;
        self.wait_response(&id, true, on_push)
    }

    pub fn call_on(
        discovery: &ExecHostDiscovery,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let mut client = Self::connect(discovery)?;
        client.call(method, params)
    }
}
