//! What the vendor socket threads share: the outgoing queue, noticing a dead
//! connection, and getting back after one.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::Value;
use tungstenite::{Error as WsError, Message};

use crate::net::Socket;

/// A connection that drops sooner than this counts as a failed try.
const HEALTHY_LEG: Duration = Duration::from_secs(5);
/// Long enough for a Wi-Fi switch or a lift ride, short enough that nobody
/// keeps talking to a dead line.
const GIVE_UP_AFTER: Duration = Duration::from_secs(60);
const FIRST_PAUSE_MS: u64 = 200;
const LONGEST_PAUSE_MS: u64 = 3_000;

const PING_EVERY: Duration = Duration::from_secs(3);
const SILENT_IS_DEAD: Duration = Duration::from_secs(9);

pub enum Outbound {
    Audio(Vec<u8>),
    Event(Value),
    Close,
}

pub enum Back {
    Open(Box<Socket>),
    /// The user hung up while we were dialing. End the session politely.
    Closing(Box<Socket>),
    /// The user hung up and there is no connection to close.
    Closed,
    Failed(String),
}

/// How long the line has been bad, across tries that opened and fell over.
#[derive(Default)]
pub struct Retry {
    since: Option<Instant>,
    tries: u32,
}

impl Retry {
    pub fn dropped(&mut self, leg: Duration) {
        if leg >= HEALTHY_LEG || self.since.is_none() {
            self.since = Some(Instant::now());
            self.tries = 0;
        }
    }

    fn pause(&mut self) -> Duration {
        let pause = (FIRST_PAUSE_MS << self.tries.min(4)).min(LONGEST_PAUSE_MS);
        self.tries += 1;
        Duration::from_millis(pause)
    }

    fn is_over(&self) -> bool {
        self.since.is_some_and(|at| at.elapsed() >= GIVE_UP_AFTER)
    }

    /// Dial until it works, the user hangs up, or it is clearly hopeless.
    /// Events that arrive meanwhile end up in `keep`; old speech is dropped.
    pub fn reopen(
        &mut self,
        rx: &Receiver<Outbound>,
        keep: &mut Vec<Value>,
        hopeless: impl Fn(&str) -> bool,
        mut open: impl FnMut() -> Result<Socket>,
    ) -> Back {
        loop {
            if wait(rx, keep, self.pause()) {
                return Back::Closed;
            }
            match open() {
                Ok(socket) if wait(rx, keep, Duration::ZERO) => {
                    return Back::Closing(Box::new(socket))
                }
                Ok(socket) => return Back::Open(Box::new(socket)),
                Err(err) => {
                    let code = err.to_string();
                    if hopeless(&code) || self.is_over() {
                        return Back::Failed(code);
                    }
                }
            }
        }
    }
}

/// Returns true once the user hung up.
fn wait(rx: &Receiver<Outbound>, keep: &mut Vec<Value>, pause: Duration) -> bool {
    let until = Instant::now() + pause;
    loop {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Outbound::Audio(_)) => {}
            Ok(Outbound::Event(event)) => keep.push(event),
            Ok(Outbound::Close) | Err(RecvTimeoutError::Disconnected) => return true,
            Err(RecvTimeoutError::Timeout) => return false,
        }
    }
}

/// A Wi-Fi drop sends no goodbye, so ask now and then whether anyone is there.
pub struct Heartbeat {
    asked: Instant,
    heard: Instant,
    /// Some servers never answer. Then silence proves nothing.
    answers: bool,
}

impl Heartbeat {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            asked: now,
            heard: now,
            answers: false,
        }
    }

    pub fn heard(&mut self, message: &Message) {
        self.heard = Instant::now();
        self.answers |= matches!(message, Message::Pong(_));
    }

    /// Returns false once the connection is dead.
    pub fn beat(&mut self, socket: &mut Socket) -> bool {
        if self.answers && self.heard.elapsed() >= SILENT_IS_DEAD {
            return false;
        }
        if self.asked.elapsed() < PING_EVERY {
            return true;
        }
        self.asked = Instant::now();
        socket.send(Message::Ping(Vec::new().into())).is_ok()
    }
}

pub fn send_json(socket: &mut Socket, value: &Value) -> Result<(), WsError> {
    socket.send(Message::Text(value.to_string().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use serde_json::json;
    use std::sync::mpsc;

    #[test]
    fn a_bad_line_is_retried_but_a_bad_key_is_not() {
        let (_tx, rx) = mpsc::channel();
        let mut tries = 0;
        let mut retry = Retry::default();
        retry.dropped(Duration::ZERO);
        let back = retry.reopen(
            &rx,
            &mut Vec::new(),
            |code| code == "key",
            || {
                tries += 1;
                Err(anyhow!(if tries < 3 { "network" } else { "key" }))
            },
        );
        assert!(matches!(back, Back::Failed(code) if code == "key"));
        assert_eq!(tries, 3);
    }

    #[test]
    fn hanging_up_stops_the_dialing_and_events_survive_the_wait() {
        let (tx, rx) = mpsc::channel();
        tx.send(Outbound::Audio(vec![0; 640])).unwrap();
        tx.send(Outbound::Event(json!({"n": 1}))).unwrap();
        let mut keep = Vec::new();
        assert!(!wait(&rx, &mut keep, Duration::from_millis(5)));
        assert_eq!(keep, [json!({"n": 1})]);

        tx.send(Outbound::Close).unwrap();
        let mut retry = Retry::default();
        retry.dropped(Duration::ZERO);
        let back = retry.reopen(
            &rx,
            &mut keep,
            |_| false,
            || panic!("must not dial after hanging up"),
        );
        assert!(matches!(back, Back::Closed));
    }

    #[test]
    fn the_clock_restarts_only_after_a_healthy_stretch() {
        let mut retry = Retry {
            since: Some(Instant::now() - GIVE_UP_AFTER),
            tries: 6,
        };
        retry.dropped(Duration::from_secs(1));
        assert!(retry.is_over(), "opening and falling over is not progress");
        retry.dropped(HEALTHY_LEG);
        assert!(!retry.is_over());
        assert_eq!(retry.pause(), Duration::from_millis(FIRST_PAUSE_MS));
    }
}
