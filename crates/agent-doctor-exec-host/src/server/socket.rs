//! Per-client WebSocket loop (mirrors link_daemon backpressure pattern).

use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tungstenite::{accept, Message, WebSocket};

use super::dispatch::dispatch_text;
use super::HostState;
use crate::protocol::{HostPush, HostResponse};

pub(crate) enum OutboundFrame {
    Text(String),
    Pong(Vec<u8>),
}

#[derive(Clone)]
pub struct HostSocket {
    tx: Sender<OutboundFrame>,
}

impl HostSocket {
    pub fn from_sender(tx: Sender<OutboundFrame>) -> Self {
        Self { tx }
    }

    pub fn send_response(&self, response: &HostResponse) -> Result<()> {
        let body = serde_json::to_string(response).context("encode host response")?;
        self.tx
            .send(OutboundFrame::Text(body))
            .map_err(|_| anyhow::anyhow!("exec host connection closed"))?;
        Ok(())
    }

    pub fn send_push(&self, push: &HostPush) -> Result<()> {
        let body = serde_json::to_string(push).context("encode host push")?;
        self.tx
            .send(OutboundFrame::Text(body))
            .map_err(|_| anyhow::anyhow!("exec host connection closed"))?;
        Ok(())
    }

    fn send_pong(&self, data: Vec<u8>) {
        let _ = self.tx.send(OutboundFrame::Pong(data));
    }
}

pub(crate) struct AcceptedHostSocket {
    ws: WebSocket<TcpStream>,
}

pub fn open_socket(stream: TcpStream) -> Result<AcceptedHostSocket> {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let ws = accept(stream).context("websocket handshake")?;
    Ok(AcceptedHostSocket { ws })
}

impl AcceptedHostSocket {
    pub(crate) fn serve(mut self, first_text: Option<&str>, state: Arc<HostState>) {
        let (tx, rx) = mpsc::channel::<OutboundFrame>();
        let socket = HostSocket::from_sender(tx);
        if let Some(text) = first_text {
            if let Err(err) = dispatch_text(&socket, text, state.clone()) {
                eprintln!("[exec-host] dispatch initial: {err:#}");
            }
        }
        loop {
            if drain_outbound(&mut self.ws, &rx).is_err() {
                break;
            }
            let _ = self
                .ws
                .get_mut()
                .set_read_timeout(Some(Duration::from_millis(15)));
            match self.ws.read() {
                Ok(Message::Text(text)) => {
                    if let Err(err) = dispatch_text(&socket, &text, state.clone()) {
                        eprintln!("[exec-host] dispatch: {err:#}");
                    }
                }
                Ok(Message::Ping(data)) => socket.send_pong(data.to_vec()),
                Ok(Message::Close(_) | Message::Binary(_)) => {
                    let _ = drain_outbound(&mut self.ws, &rx);
                    break;
                }
                Ok(Message::Pong(_) | Message::Frame(_)) => {}
                Err(tungstenite::Error::Io(err))
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
    }
}

fn drain_outbound(ws: &mut WebSocket<TcpStream>, rx: &Receiver<OutboundFrame>) -> Result<()> {
    while let Ok(frame) = rx.try_recv() {
        let msg = match frame {
            OutboundFrame::Text(body) => Message::Text(body.into()),
            OutboundFrame::Pong(data) => Message::Pong(data.into()),
        };
        ws.send(msg).context("write host frame")?;
    }
    Ok(())
}
