//! TLS WebSocket dialing that follows the app's network proxy plan.
//!
//! `tungstenite::connect` always dials directly, so a user whose overseas
//! traffic goes through a local proxy could never reach an overseas model.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use tungstenite::http::{Request, Uri};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{HandshakeError, WebSocket};

pub type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

const DIAL_TIMEOUT: Duration = Duration::from_secs(8);
/// Reads return this often so one thread can both send and receive.
const POLL_READ: Duration = Duration::from_millis(20);
/// A write that cannot leave for this long means the line is gone.
const STUCK_WRITE: Duration = Duration::from_secs(4);

/// HTTP proxy for overseas HTTPS traffic, if the app picked one.
pub fn https_proxy() -> Option<String> {
    agent_doctor_core::proxy::current().https_proxy
}

pub fn connect_ws(request: Request<()>, proxy: Option<&str>) -> Result<Socket> {
    let host = request.uri().host().context("missing host")?.to_string();
    let port = request.uri().port_u16().unwrap_or(443);
    let tcp = match proxy {
        Some(proxy) => dial_through_proxy(proxy, &host, port)?,
        None => dial(&host, port)?,
    };
    let (mut socket, _) = tungstenite::client_tls(request, tcp).map_err(|err| match err {
        HandshakeError::Failure(err) => anyhow!(err),
        HandshakeError::Interrupted(_) => anyhow!("websocket handshake timed out"),
    })?;
    let tcp = match socket.get_mut() {
        MaybeTlsStream::Plain(tcp) => tcp,
        MaybeTlsStream::Rustls(tls) => tls.get_mut(),
        _ => bail!("unexpected tls stream"),
    };
    tcp.set_read_timeout(Some(POLL_READ))?;
    tcp.set_write_timeout(Some(STUCK_WRITE))?;
    Ok(socket)
}

fn dial(host: &str, port: u16) -> Result<TcpStream> {
    let mut last = None;
    for addr in (host, port)
        .to_socket_addrs()
        .context("dns lookup failed")?
    {
        match TcpStream::connect_timeout(&addr, DIAL_TIMEOUT) {
            Ok(tcp) => {
                tcp.set_nodelay(true)?;
                tcp.set_read_timeout(Some(DIAL_TIMEOUT))?;
                tcp.set_write_timeout(Some(DIAL_TIMEOUT))?;
                return Ok(tcp);
            }
            Err(err) => last = Some(err),
        }
    }
    Err(last.map_or_else(|| anyhow!("no address for {host}"), Into::into))
}

fn dial_through_proxy(proxy: &str, host: &str, port: u16) -> Result<TcpStream> {
    let uri: Uri = proxy.parse().context("invalid proxy address")?;
    if uri.scheme_str() != Some("http") {
        bail!("only http proxies are supported");
    }
    let authority = uri.authority().context("proxy has no host")?;
    let mut tcp = dial(authority.host(), authority.port_u16().unwrap_or(80))?;
    let auth = authority
        .as_str()
        .rsplit_once('@')
        .map(|(user, _)| format!("Proxy-Authorization: Basic {}\r\n", STANDARD.encode(user)))
        .unwrap_or_default();
    tcp.write_all(
        format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n{auth}\r\n").as_bytes(),
    )?;

    // One byte at a time: anything past the blank line belongs to TLS.
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 8192 || tcp.read(&mut byte)? == 0 {
            bail!("proxy closed the connection");
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let status = head.split_whitespace().nth(1).unwrap_or("");
    if status != "200" {
        bail!("proxy refused the connection: {status}");
    }
    Ok(tcp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn fake_proxy(reply: &'static str) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://me:pw@{}", listener.local_addr().unwrap());
        let seen = thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let n = tcp.read(&mut buf).unwrap();
            tcp.write_all(reply.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        (url, seen)
    }

    #[test]
    fn tunnels_through_an_http_proxy_and_leaves_later_bytes_unread() {
        let (url, seen) = fake_proxy("HTTP/1.1 200 OK\r\n\r\nTLS");
        let mut tcp = dial_through_proxy(&url, "example.com", 443).unwrap();
        let mut rest = [0u8; 3];
        tcp.read_exact(&mut rest).unwrap();
        assert_eq!(&rest, b"TLS");
        let request = seen.join().unwrap();
        assert!(request.starts_with("CONNECT example.com:443 HTTP/1.1\r\n"));
        assert!(request.contains(&format!("Basic {}\r\n", STANDARD.encode("me:pw"))));
    }

    #[test]
    fn reports_a_proxy_that_refuses() {
        let (url, seen) = fake_proxy("HTTP/1.1 407 Proxy Authentication Required\r\n\r\n");
        let err = dial_through_proxy(&url, "example.com", 443).unwrap_err();
        assert!(err.to_string().contains("407"));
        seen.join().unwrap();
    }
}
