//! Same-LAN discovery for computers that already have this client open.
//!
//! A computer on the same account announces a signed beacon and can be used
//! without the share switch. The signature has to match the key that computer
//! published to the account site. A name or account id in the clear is not
//! enough.
//!
//! Other accounts stay hidden until this computer's switch is on. The first
//! use asks for 允许; later uses from that computer are trusted.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use tungstenite::{client::client as ws_client, Message};

use super::link_client::LinkClient;
use super::link_daemon::{open_link_socket, AcceptedLinkSocket};
use super::link_protocol::{LinkHello, LinkResponse, LINK_DAEMON_PORT};
use super::registry::remote_root_dir;

const DISCOVERY_PORT: u16 = 18766;
const LINK_PORT: u16 = 18767;
const SEEN_FOR: Duration = Duration::from_secs(8);
const ASK_FOR: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Beacon {
    v: u8,
    id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    name: String,
    port: u16,
    /// Account computer id. Omitted on the v1 packet so older apps still see us.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    account: String,
    /// Unix seconds. Present on the signed same-account packet.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    t: u64,
    /// Signature over the beacon fields. Present on the signed packet.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    sig: String,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NearbyComputer {
    pub id: String,
    pub name: String,
    pub addr: String,
    pub port: u16,
    /// Account computer id, when the beacon named one. Empty for older apps.
    #[serde(default)]
    pub account: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NearbyAsk {
    pub id: String,
    pub name: String,
}

/// Saved LAN peer coordinates so later prompts, cancels, and permission
/// replies can each open their own authenticated WebSocket without blocking on
/// one shared socket.
#[derive(Debug, Clone)]
pub struct NearbyEndpoint {
    pub peer_id: String,
    pub addr: String,
    pub port: u16,
    /// Account computer id once that computer's beacon signature checked out.
    /// Empty when this peer is visible only because its switch is on.
    pub account: String,
}

struct SeenPeer {
    name: String,
    addr: IpAddr,
    port: u16,
    seen: Instant,
    account: String,
    /// Visible to other accounts because its switch is on.
    open: bool,
    /// Signature matched a key from this account.
    verified: bool,
}

struct AskWait {
    id: String,
    name: String,
    slot: Arc<(Mutex<Option<bool>>, Condvar)>,
}

struct Gate {
    trusted: Vec<String>,
    allowed_ips: HashMap<IpAddr, Instant>,
    asks: Vec<AskWait>,
}

static GATE: Mutex<Option<Gate>> = Mutex::new(None);
static PEERS: Mutex<Option<HashMap<String, SeenPeer>>> = Mutex::new(None);
static SELF_ID: Mutex<Option<String>> = Mutex::new(None);
static STARTED: AtomicBool = AtomicBool::new(false);
static SHARING: AtomicBool = AtomicBool::new(false);

pub fn this_computer_name() -> String {
    computer_name()
}

fn share_path() -> Option<std::path::PathBuf> {
    remote_root_dir().map(|dir| dir.join("lan-sharing"))
}

fn load_sharing() -> bool {
    share_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .is_some_and(|text| text.trim() == "1")
}

/// Whether this computer is visible to others on the same network.
/// Missing preference means closed.
pub fn nearby_sharing() -> bool {
    SHARING.load(Ordering::SeqCst)
}

pub fn set_nearby_sharing(enabled: bool) {
    SHARING.store(enabled, Ordering::SeqCst);
    let Some(path) = share_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, if enabled { "1" } else { "0" });
}

fn computer_name() -> String {
    hostname::get()
        .ok()
        .and_then(|name| name.into_string().ok())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "这台电脑".into())
}

fn self_id() -> String {
    if let Ok(guard) = SELF_ID.lock() {
        if let Some(id) = guard.as_ref() {
            return id.clone();
        }
    }
    let fresh = load_or_create_id();
    if let Ok(mut guard) = SELF_ID.lock() {
        if guard.is_none() {
            *guard = Some(fresh.clone());
        }
        return guard.clone().unwrap_or(fresh);
    }
    fresh
}

fn id_path() -> Option<std::path::PathBuf> {
    remote_root_dir().map(|dir| dir.join("lan-id"))
}

fn trust_path() -> Option<std::path::PathBuf> {
    remote_root_dir().map(|dir| dir.join("lan-trusted.json"))
}

fn load_or_create_id() -> String {
    if let Some(path) = id_path() {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let id = text.trim().to_string();
            if !id.is_empty() {
                return id;
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, &id);
        return id;
    }
    uuid::Uuid::new_v4().to_string()
}

fn load_trusted() -> Vec<String> {
    let Some(path) = trust_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&text).unwrap_or_default()
}

fn save_trusted(ids: &[String]) {
    let Some(path) = trust_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string(ids) {
        let _ = std::fs::write(path, text);
    }
}

fn with_gate<T>(f: impl FnOnce(&mut Gate) -> T) -> Option<T> {
    let mut guard = GATE.lock().ok()?;
    let gate = guard.get_or_insert_with(|| Gate {
        trusted: load_trusted(),
        allowed_ips: HashMap::new(),
        asks: Vec::new(),
    });
    Some(f(gate))
}

pub fn spawn_lan_link() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    SHARING.store(load_sharing(), Ordering::SeqCst);
    let listener = match TcpListener::bind(("0.0.0.0", LINK_PORT)) {
        Ok(listener) => listener,
        Err(err) => {
            STARTED.store(false, Ordering::SeqCst);
            eprintln!("[lan-link] listen failed: {err}");
            return;
        }
    };
    let socket = match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
        Ok(socket) => socket,
        Err(err) => {
            STARTED.store(false, Ordering::SeqCst);
            eprintln!("[lan-link] discovery failed: {err}");
            return;
        }
    };
    let _ = socket.set_broadcast(true);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(400)));
    let sender = match socket.try_clone() {
        Ok(sender) => sender,
        Err(err) => {
            eprintln!("[lan-link] discovery clone failed: {err}");
            return;
        }
    };
    super::account_link::spawn_account_peer_refresh();
    let _ = thread::Builder::new()
        .name("ad-lan-listen".into())
        .spawn(move || accept_links(listener));
    let _ = thread::Builder::new()
        .name("ad-lan-beacon".into())
        .spawn(move || announce(sender));
    let _ = thread::Builder::new()
        .name("ad-lan-scan".into())
        .spawn(move || collect(socket));
}

fn announce(socket: UdpSocket) {
    let dest = SocketAddr::from((Ipv4Addr::BROADCAST, DISCOVERY_PORT));
    loop {
        let id = self_id();
        let name = computer_name();
        let account = signed_in_account_id();
        if super::account_link::is_account_id(&account) {
            let t = unix_now();
            let message = beacon_message(&id, &account, LINK_PORT, t);
            if let Ok(sig) = super::account_link::sign_account_message(&message) {
                let beacon = Beacon {
                    v: 3,
                    id: id.clone(),
                    name: String::new(),
                    port: LINK_PORT,
                    account: account.clone(),
                    t,
                    sig,
                };
                if let Ok(bytes) = serde_json::to_vec(&beacon) {
                    let _ = socket.send_to(&bytes, dest);
                }
            }
        }
        if nearby_sharing() {
            for beacon in [
                Beacon {
                    v: 1,
                    id: id.clone(),
                    name: name.clone(),
                    port: LINK_PORT,
                    account: String::new(),
                    t: 0,
                    sig: String::new(),
                },
                Beacon {
                    v: 2,
                    id,
                    name,
                    port: LINK_PORT,
                    account,
                    t: 0,
                    sig: String::new(),
                },
            ] {
                if let Ok(bytes) = serde_json::to_vec(&beacon) {
                    let _ = socket.send_to(&bytes, dest);
                }
            }
        }
        thread::sleep(Duration::from_secs(2));
    }
}

fn collect(socket: UdpSocket) {
    let mut buf = [0u8; 4096];
    loop {
        let Ok((n, from)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let Ok(beacon) = serde_json::from_slice::<Beacon>(&buf[..n]) else {
            continue;
        };
        if beacon.id.is_empty() || beacon.id.len() > 80 || beacon.id == self_id() {
            continue;
        }
        if beacon.v == 3 {
            if let Some(name) = verified_beacon_name(&beacon) {
                remember_verified(&beacon, from.ip(), &name);
            }
            continue;
        }
        if beacon.v == 1 || beacon.v == 2 {
            remember_open(&beacon, from.ip());
        }
    }
}

pub fn list_nearby() -> Vec<NearbyComputer> {
    let Ok(guard) = PEERS.lock() else {
        return Vec::new();
    };
    let Some(peers) = guard.as_ref() else {
        return Vec::new();
    };
    let now = Instant::now();
    let mut rows: Vec<NearbyComputer> = peers
        .iter()
        .filter(|(_, peer)| {
            now.duration_since(peer.seen) < SEEN_FOR && (peer.open || peer.verified)
        })
        .map(|(id, peer)| NearbyComputer {
            id: id.clone(),
            name: if peer.name.trim().is_empty() {
                "这台电脑".into()
            } else {
                peer.name.clone()
            },
            addr: peer.addr.to_string(),
            port: peer.port,
            account: if peer.verified {
                peer.account.clone()
            } else {
                String::new()
            },
        })
        .collect();
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    rows
}

fn signed_in_account_id() -> String {
    if !crate::skills::teamups_channel_signed_in().unwrap_or(false) {
        return String::new();
    }
    super::account_link::saved_account_client_id()
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn beacon_time_ok(t: u64, now: u64) -> bool {
    t != 0 && now.abs_diff(t) <= 45
}

fn beacon_message(id: &str, account: &str, port: u16, t: u64) -> String {
    format!("beacon\n{id}\n{account}\n{port}\n{t}")
}

fn server_proof_message(
    client_nonce: &str,
    server_nonce: &str,
    client_lan_id: &str,
    server_account: &str,
) -> String {
    format!("server\n{client_nonce}\n{server_nonce}\n{client_lan_id}\n{server_account}")
}

fn client_proof_message(
    client_nonce: &str,
    server_nonce: &str,
    server_account: &str,
    client_account: &str,
) -> String {
    format!("client\n{client_nonce}\n{server_nonce}\n{server_account}\n{client_account}")
}

fn valid_nonce(value: &str) -> bool {
    let n = value.len();
    (16..=80).contains(&n)
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

fn verified_beacon_name(beacon: &Beacon) -> Option<String> {
    if beacon.port == 0 || beacon.sig.is_empty() || !beacon_time_ok(beacon.t, unix_now()) {
        return None;
    }
    let (name, ssh_pub) = super::account_link::account_peer(&beacon.account)?;
    let message = beacon_message(&beacon.id, &beacon.account, beacon.port, beacon.t);
    if !super::account_link::verify_account_message(&ssh_pub, &message, &beacon.sig) {
        return None;
    }
    Some(name)
}

fn remember_open(beacon: &Beacon, addr: IpAddr) {
    let Ok(mut guard) = PEERS.lock() else {
        return;
    };
    let peers = guard.get_or_insert_with(HashMap::new);
    match peers.get_mut(&beacon.id) {
        Some(peer) => {
            peer.addr = addr;
            peer.port = beacon.port;
            peer.seen = Instant::now();
            peer.open = true;
            if !peer.verified && !beacon.name.trim().is_empty() {
                peer.name = beacon.name.clone();
            }
        }
        None => {
            peers.insert(
                beacon.id.clone(),
                SeenPeer {
                    name: beacon.name.clone(),
                    addr,
                    port: beacon.port,
                    seen: Instant::now(),
                    account: String::new(),
                    open: true,
                    verified: false,
                },
            );
        }
    }
}

fn remember_verified(beacon: &Beacon, addr: IpAddr, name: &str) {
    let Ok(mut guard) = PEERS.lock() else {
        return;
    };
    let peers = guard.get_or_insert_with(HashMap::new);
    match peers.get_mut(&beacon.id) {
        Some(peer) => {
            peer.addr = addr;
            peer.port = beacon.port;
            peer.seen = Instant::now();
            peer.verified = true;
            peer.account = beacon.account.clone();
            if !name.trim().is_empty() {
                peer.name = name.to_string();
            }
        }
        None => {
            peers.insert(
                beacon.id.clone(),
                SeenPeer {
                    name: name.to_string(),
                    addr,
                    port: beacon.port,
                    seen: Instant::now(),
                    account: beacon.account.clone(),
                    open: false,
                    verified: true,
                },
            );
        }
    }
}

fn accept_same_account(
    socket: &mut AcceptedLinkSocket,
    request_id: &str,
    hello: &LanHello,
) -> Result<bool> {
    if !valid_nonce(&hello.nonce) {
        refuse_unconfirmed(socket, request_id)?;
        return Ok(false);
    }
    let server_account = signed_in_account_id();
    if !super::account_link::is_account_id(&server_account) {
        refuse_unconfirmed(socket, request_id)?;
        return Ok(false);
    }
    let server_nonce = uuid::Uuid::new_v4().to_string();
    let message = server_proof_message(&hello.nonce, &server_nonce, &hello.id, &server_account);
    let Ok(sig) = super::account_link::sign_account_message(&message) else {
        refuse_unconfirmed(socket, request_id)?;
        return Ok(false);
    };
    socket.send_response(&LinkResponse {
        id: request_id.to_string(),
        ok: true,
        result: Some(serde_json::json!({
            "step": "challenge",
            "nonce": server_nonce,
            "account": server_account,
            "sig": sig,
        })),
        error: None,
    })?;
    let Some(proof_text) = socket.next_text()? else {
        return Ok(false);
    };
    let Some(client_sig) = lan_proof(&proof_text) else {
        refuse_unconfirmed(socket, request_id)?;
        return Ok(false);
    };
    let Some((_, ssh_pub)) = super::account_link::account_peer(&hello.account) else {
        refuse_unconfirmed(socket, request_id)?;
        return Ok(false);
    };
    let message =
        client_proof_message(&hello.nonce, &server_nonce, &server_account, &hello.account);
    if !super::account_link::verify_account_message(&ssh_pub, &message, &client_sig) {
        refuse_unconfirmed(socket, request_id)?;
        return Ok(false);
    }
    Ok(true)
}

fn refuse_unconfirmed(socket: &mut AcceptedLinkSocket, request_id: &str) -> Result<()> {
    socket.send_response(&LinkResponse {
        id: request_id.to_string(),
        ok: false,
        result: None,
        error: Some("没能确认这是同一账号的电脑。".into()),
    })
}

fn lan_proof(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("method")?.as_str()? != "lan.proof" {
        return None;
    }
    let sig = value
        .get("params")?
        .get("sig")?
        .as_str()?
        .trim()
        .to_string();
    if sig.is_empty() || sig.len() > 1500 {
        return None;
    }
    Some(sig)
}

fn answer_challenge(
    ws: &mut tungstenite::WebSocket<TcpStream>,
    client_nonce: &str,
    expected_account: &str,
    result: &serde_json::Value,
) -> Result<()> {
    let server_nonce = result
        .get("nonce")
        .and_then(|nonce| nonce.as_str())
        .unwrap_or("")
        .trim();
    let server_account = result
        .get("account")
        .and_then(|account| account.as_str())
        .unwrap_or("")
        .trim();
    let server_sig = result
        .get("sig")
        .and_then(|sig| sig.as_str())
        .unwrap_or("")
        .trim();
    if !valid_nonce(server_nonce) || !super::account_link::is_account_id(server_account) {
        bail!("没能确认这是同一账号的电脑。");
    }
    if !expected_account.is_empty() && expected_account != server_account {
        bail!("没能确认这是同一账号的电脑。");
    }
    let Some((_, ssh_pub)) = super::account_link::account_peer(server_account) else {
        bail!("没能确认这是同一账号的电脑。");
    };
    let message = server_proof_message(client_nonce, server_nonce, &self_id(), server_account);
    if !super::account_link::verify_account_message(&ssh_pub, &message, server_sig) {
        bail!("没能确认这是同一账号的电脑。");
    }
    let client_account = signed_in_account_id();
    let message = client_proof_message(client_nonce, server_nonce, server_account, &client_account);
    let sig = super::account_link::sign_account_message(&message)
        .context("没能确认这是同一账号的电脑。")?;
    let body = serde_json::json!({
        "id": "1",
        "method": "lan.proof",
        "params": { "sig": sig }
    });
    ws.send(Message::Text(body.to_string().into()))
        .context("没能发出连接请求")?;
    Ok(())
}

pub fn pending_asks() -> Vec<NearbyAsk> {
    with_gate(|gate| {
        gate.asks
            .iter()
            .map(|ask| NearbyAsk {
                id: ask.id.clone(),
                name: ask.name.clone(),
            })
            .collect()
    })
    .unwrap_or_default()
}

pub fn decide_ask(id: &str, allow: bool) {
    let Some(slot) = with_gate(|gate| {
        let index = gate.asks.iter().position(|ask| ask.id == id);
        let slot = index.map(|index| gate.asks.remove(index).slot);
        if allow && slot.is_some() && !gate.trusted.iter().any(|saved| saved == id) {
            gate.trusted.push(id.to_string());
            save_trusted(&gate.trusted);
        }
        slot
    }) else {
        return;
    };
    if let Some(slot) = slot {
        if let Ok(mut decision) = slot.0.lock() {
            *decision = Some(allow);
            slot.1.notify_all();
        }
    }
}

fn accept_links(listener: TcpListener) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            thread::sleep(Duration::from_millis(200));
            continue;
        };
        let ip = stream.peer_addr().ok().map(|addr| addr.ip());
        let _ = stream.set_nodelay(true);
        thread::spawn(move || {
            if let Err(err) = handle_lan_client(stream, ip) {
                eprintln!("[lan-link] client ended: {err:#}");
            }
        });
    }
}

fn account_peer_ready(hello: &LanHello) -> bool {
    if super::account_link::account_peer(&hello.account).is_some() {
        return true;
    }
    if !super::account_link::is_account_id(&hello.account)
        || hello.account == signed_in_account_id()
    {
        return false;
    }
    super::account_link::refresh_account_peer_keys_if_stale(Duration::from_secs(10));
    super::account_link::account_peer(&hello.account).is_some()
}

fn handle_lan_client(stream: TcpStream, ip: Option<IpAddr>) -> Result<()> {
    let mut socket = open_link_socket(stream)?;
    let Some(text) = socket.next_text()? else {
        return Ok(());
    };
    if let Some(hello) = lan_hello(&text) {
        if account_peer_ready(&hello) {
            let request_id = hello_id(&text);
            if !accept_same_account(&mut socket, &request_id, &hello)? {
                return Ok(());
            }
            if let Some(ip) = ip {
                allow_ip(ip);
            }
            socket.send_response(&LinkResponse {
                id: request_id,
                ok: true,
                result: Some(serde_json::to_value(local_hello())?),
                error: None,
            })?;
            socket.serve(None);
            return Ok(());
        }
        if !nearby_sharing() {
            return refuse_closed(&mut socket, &text);
        }
        if !is_trusted(&hello.id) && !wait_for_allow(&hello.id, &hello.name) {
            let _ = socket.send_response(&LinkResponse {
                id: hello_id(&text),
                ok: false,
                result: None,
                error: Some("那边还没有允许。".into()),
            });
            return Ok(());
        }
        if !nearby_sharing() {
            return refuse_closed(&mut socket, &text);
        }
        if let Some(ip) = ip {
            allow_ip(ip);
        }
        socket.send_response(&LinkResponse {
            id: hello_id(&text),
            ok: true,
            result: Some(serde_json::to_value(local_hello())?),
            error: None,
        })?;
        socket.serve(None);
        return Ok(());
    }
    if !nearby_sharing() {
        return refuse_closed(&mut socket, &text);
    }
    let allowed = ip.map(ip_allowed).unwrap_or(false);
    if !allowed {
        let _ = socket.send_response(&LinkResponse {
            id: hello_id(&text),
            ok: false,
            result: None,
            error: Some("这台电脑还没有允许。".into()),
        });
        return Ok(());
    }
    socket.serve(Some(&text));
    Ok(())
}

fn refuse_closed(socket: &mut AcceptedLinkSocket, text: &str) -> Result<()> {
    let _ = socket.send_response(&LinkResponse {
        id: hello_id(text),
        ok: false,
        result: None,
        error: Some("这台电脑还没有开放。".into()),
    });
    Ok(())
}

fn local_hello() -> LinkHello {
    LinkHello {
        computer_name: computer_name(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        daemon_port: LINK_DAEMON_PORT,
    }
}

struct LanHello {
    id: String,
    name: String,
    account: String,
    nonce: String,
}

fn lan_hello(text: &str) -> Option<LanHello> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("method")?.as_str()? != "lan.hello" {
        return None;
    }
    let params = value.get("params")?;
    let id = params.get("id")?.as_str()?.trim().to_string();
    if id.is_empty() || id.len() > 80 {
        return None;
    }
    let name = params
        .get("name")
        .and_then(|name| name.as_str())
        .unwrap_or("另一台电脑")
        .trim()
        .to_string();
    let account = params
        .get("account")
        .and_then(|account| account.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let nonce = params
        .get("nonce")
        .and_then(|nonce| nonce.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Some(LanHello {
        id,
        name,
        account,
        nonce,
    })
}

fn hello_id(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|value| value.get("id")?.as_str().map(str::to_string))
        .unwrap_or_else(|| "1".into())
}

fn is_trusted(id: &str) -> bool {
    with_gate(|gate| gate.trusted.iter().any(|saved| saved == id)).unwrap_or(false)
}

fn allow_ip(ip: IpAddr) {
    let _ = with_gate(|gate| {
        gate.allowed_ips.insert(ip, Instant::now());
    });
}

fn ip_allowed(ip: IpAddr) -> bool {
    with_gate(|gate| {
        gate.allowed_ips.get(&ip).is_some_and(|seen| {
            Instant::now().duration_since(*seen) < Duration::from_secs(24 * 60 * 60)
        })
    })
    .unwrap_or(false)
}

fn wait_for_allow(id: &str, name: &str) -> bool {
    let slot = Arc::new((Mutex::new(None), Condvar::new()));
    let registered = with_gate(|gate| {
        gate.asks.push(AskWait {
            id: id.to_string(),
            name: name.to_string(),
            slot: slot.clone(),
        });
    });
    if registered.is_none() {
        return false;
    }
    let allowed = {
        let (lock, cv) = &*slot;
        let mut guard = lock.lock().unwrap_or_else(|err| err.into_inner());
        let started = Instant::now();
        while guard.is_none() {
            let left = ASK_FOR.saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            let (next, timeout) = cv
                .wait_timeout(guard, left)
                .unwrap_or_else(|err| err.into_inner());
            guard = next;
            if timeout.timed_out() {
                break;
            }
        }
        guard.unwrap_or(false)
    };
    let _ = with_gate(|gate| {
        gate.asks.retain(|ask| ask.id != id);
    });
    allowed
}

/// Open the other computer and keep both the peer coordinates and the first
/// live connection for later work.
pub fn connect_nearby(id: &str) -> Result<(NearbyEndpoint, LinkClient, LinkHello)> {
    let peer = list_nearby()
        .into_iter()
        .find(|peer| peer.id == id)
        .context("这台电脑刚才还在，现在看不到了。请让那边的客户端开着。")?;
    let endpoint = NearbyEndpoint {
        peer_id: peer.id,
        addr: peer.addr,
        port: peer.port,
        account: peer.account,
    };
    let (client, hello) = greet_endpoint(&endpoint, ASK_FOR + Duration::from_secs(5))?;
    Ok((endpoint, client, hello))
}

/// Open an additional authenticated socket to an already-allowed nearby
/// computer (for a prompt run, cancel, permission reply, or reconnect).
pub fn open_nearby_client(endpoint: &NearbyEndpoint) -> Result<LinkClient> {
    let refreshed = list_nearby()
        .into_iter()
        .find(|peer| peer.id == endpoint.peer_id)
        .map(|peer| NearbyEndpoint {
            peer_id: peer.id,
            addr: peer.addr,
            port: peer.port,
            account: if peer.account.is_empty() {
                endpoint.account.clone()
            } else {
                peer.account
            },
        });
    let target = refreshed.as_ref().unwrap_or(endpoint);
    let (client, _) = greet_endpoint(target, Duration::from_secs(8))?;
    Ok(client)
}

fn greet_endpoint(
    endpoint: &NearbyEndpoint,
    wait_limit: Duration,
) -> Result<(LinkClient, LinkHello)> {
    let addr = format!("{}:{}", endpoint.addr, endpoint.port);
    let stream = TcpStream::connect_timeout(
        &addr
            .parse::<SocketAddr>()
            .with_context(|| format!("地址格式不对：{addr}"))?,
        Duration::from_secs(5),
    )
    .context("连不上旁边这台电脑")?;
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
    let (mut ws, _) = ws_client(format!("ws://{addr}/ws"), stream).context("连上了，但握手失败")?;
    let client_nonce = uuid::Uuid::new_v4().to_string();
    let mut params = serde_json::json!({
        "id": self_id(),
        "name": computer_name(),
        "nonce": client_nonce,
    });
    let account = signed_in_account_id();
    if super::account_link::is_account_id(&account) {
        params["account"] = serde_json::json!(account);
    }
    let body = serde_json::json!({
        "id": "1",
        "method": "lan.hello",
        "params": params,
    });
    ws.send(Message::Text(body.to_string().into()))
        .context("没能发出连接请求")?;
    let started = Instant::now();
    loop {
        if started.elapsed() > wait_limit {
            bail!("那边还没有允许。");
        }
        let msg = match ws.read() {
            Ok(msg) => msg,
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err).context("等待那边允许时断开了"),
        };
        let Message::Text(text) = msg else {
            if matches!(msg, Message::Close(_)) {
                bail!("那边把连接关掉了");
            }
            continue;
        };
        if let Ok(response) = serde_json::from_str::<LinkResponse>(&text) {
            if response.id != "1" {
                continue;
            }
            if !response.ok {
                bail!(
                    "{}",
                    response.error.unwrap_or_else(|| "那边还没有允许。".into())
                );
            }
            let result = response.result.unwrap_or_default();
            if result.get("step").and_then(|step| step.as_str()) == Some("challenge") {
                answer_challenge(&mut ws, &client_nonce, &endpoint.account, &result)?;
                continue;
            }
            let hello: LinkHello = serde_json::from_value(result).context("那边的回应格式不对")?;
            let _ = ws.get_mut().set_read_timeout(None);
            return Ok((LinkClient::from_websocket(ws), hello));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        beacon_message, beacon_time_ok, client_proof_message, lan_hello, server_proof_message,
    };
    use crate::remote::account_link::{sign_with_key, verify_account_message};

    fn openssh_pub(key: &ssh_key::PrivateKey) -> String {
        key.public_key()
            .to_openssh()
            .unwrap()
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn reads_a_nearby_hello() {
        let text = r#"{"id":"1","method":"lan.hello","params":{"id":"abc","name":"Mac"}}"#;
        let hello = lan_hello(text).unwrap();
        assert_eq!(hello.id, "abc");
        assert_eq!(hello.name, "Mac");
        assert!(hello.account.is_empty());
        assert!(hello.nonce.is_empty());
        assert!(lan_hello(r#"{"id":"1","method":"ping"}"#).is_none());
    }

    #[test]
    fn a_signed_beacon_fails_when_the_account_or_key_changes() {
        let key = ssh_key::PrivateKey::random(
            &mut ssh_key::rand_core::OsRng,
            ssh_key::Algorithm::Ed25519,
        )
        .unwrap();
        let other = ssh_key::PrivateKey::random(
            &mut ssh_key::rand_core::OsRng,
            ssh_key::Algorithm::Ed25519,
        )
        .unwrap();
        let message = beacon_message("lan-1", "ad-home", 18767, 100);
        let signature = sign_with_key(&key, &message).unwrap();
        assert!(verify_account_message(
            &openssh_pub(&key),
            &message,
            &signature
        ));
        assert!(!verify_account_message(
            &openssh_pub(&key),
            &beacon_message("lan-1", "ad-other", 18767, 100),
            &signature
        ));
        assert!(!verify_account_message(
            &openssh_pub(&other),
            &message,
            &signature
        ));
        assert!(beacon_time_ok(100, 140));
        assert!(!beacon_time_ok(100, 200));
        assert!(!beacon_time_ok(0, 10));
    }

    #[test]
    fn the_two_proofs_are_not_the_same_message() {
        let server = server_proof_message("client-nonce-1", "server-nonce-1", "lan-1", "ad-server");
        let client =
            client_proof_message("client-nonce-1", "server-nonce-1", "ad-server", "ad-client");
        assert_ne!(server, client);
    }
}
