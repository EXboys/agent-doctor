//! A tiny local website per trial. It keeps its own record of what the agent
//! did, so the checker never has to trust the agent's words.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result};

pub type Fields = BTreeMap<String, String>;

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub fields: Fields,
}

impl Request {
    pub fn get(&self, key: &str) -> &str {
        self.fields.get(key).map(|v| v.trim()).unwrap_or("")
    }

    pub fn is_post(&self) -> bool {
        self.method == "POST"
    }
}

/// What happened on the site during one trial.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SiteState {
    /// Paths visited, in order.
    pub visits: Vec<String>,
    /// Accepted submissions: (action, fields).
    pub records: Vec<(String, Fields)>,
    /// Submissions the site refused.
    pub rejected: Vec<(String, Fields)>,
}

impl SiteState {
    pub fn record(&mut self, action: &str, fields: &Fields) {
        self.records.push((action.to_string(), fields.clone()));
    }

    pub fn of(&self, action: &str) -> Vec<&Fields> {
        self.records
            .iter()
            .filter(|(name, _)| name == action)
            .map(|(_, fields)| fields)
            .collect()
    }
}

pub type Handler = Arc<dyn Fn(&Request, &mut SiteState) -> Option<String> + Send + Sync>;

pub struct Site {
    port: u16,
    state: Arc<Mutex<SiteState>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Site {
    pub fn start(handler: Handler) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").context("start eval website")?;
        let port = listener.local_addr()?.port();
        let state = Arc::new(Mutex::new(SiteState::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let state = state.clone();
            let stop = stop.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    // Chrome opens idle sockets ahead of time; one must not block the rest.
                    let state = state.clone();
                    let handler = handler.clone();
                    std::thread::spawn(move || {
                        let _ = serve(stream, &handler, &state);
                    });
                }
            })
        };
        Ok(Self {
            port,
            state,
            stop,
            thread: Some(thread),
        })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn state(&self) -> SiteState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Plain HTTP call, used by the reference solutions.
    pub fn call(&self, method: &str, path: &str, fields: &[(&str, &str)]) -> Result<String> {
        let body = fields
            .iter()
            .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        let (target, body) = if method == "GET" && !body.is_empty() {
            (format!("{path}?{body}"), String::new())
        } else {
            (path.to_string(), body)
        };
        let mut stream = TcpStream::connect(("127.0.0.1", self.port))?;
        write!(
            stream,
            "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        let mut out = String::new();
        stream.read_to_string(&mut out)?;
        if !out.starts_with("HTTP/1.1 200") {
            anyhow::bail!("{method} {path}: {}", out.lines().next().unwrap_or(""));
        }
        Ok(out)
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(stream: TcpStream, handler: &Handler, state: &Mutex<SiteState>) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    if reader.read_line(&mut first)? == 0 {
        return Ok(());
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0).min(1 << 20);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let mut fields = parse_form(query);
    fields.extend(parse_form(&String::from_utf8_lossy(&body)));
    let request = Request {
        method,
        path: decode(path),
        fields,
    };
    let page = if request.path == "/favicon.ico" {
        None
    } else {
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .visits
            .push(format!("{} {}", request.method, request.path));
        handler(&request, &mut state)
    };
    let (status, body) = match page {
        Some(body) => ("200 OK", body),
        None => (
            "404 Not Found",
            page_html(
                "找不到页面",
                "<h1>找不到页面</h1><a href=\"/\">回到首页</a>",
            ),
        ),
    };
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()?;
    Ok(())
}

fn parse_form(raw: &str) -> Fields {
    raw.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(&k.replace('+', " ")), decode(&v.replace('+', " ")))
        })
        .collect()
}

fn decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(raw: &str) -> String {
    raw.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub fn esc(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn page_html(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"zh\"><head><meta charset=\"utf-8\"><title>{t}</title><style>\
body{{font-family:sans-serif;max-width:760px;margin:24px auto;line-height:1.6}}\
input,textarea{{font-size:15px;margin:4px 0}}button{{font-size:15px;padding:6px 14px;margin:6px 4px 6px 0}}\
td,th{{border:1px solid #ccc;padding:4px 10px}}table{{border-collapse:collapse}}.err{{color:#b00}}\
</style></head><body>{body}</body></html>",
        t = esc(title)
    )
}

pub fn input(name: &str, label: &str, value: &str) -> String {
    format!(
        "<p><label for=\"{name}\">{l}</label><br><input id=\"{name}\" name=\"{name}\" type=\"text\" value=\"{}\"></p>",
        esc(value),
        l = esc(label)
    )
}

pub fn choice(kind: &str, name: &str, value: &str, label: &str, checked: bool) -> String {
    let id = format!("{name}-{}", encode(value).replace('%', ""));
    format!(
        "<div><input type=\"{kind}\" id=\"{id}\" name=\"{name}\" value=\"{}\"{}><label for=\"{id}\">{}</label></div>",
        esc(value),
        if checked { " checked" } else { "" },
        esc(label)
    )
}

pub fn form(action: &str, inner: &str, button: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{action}\" accept-charset=\"utf-8\">{inner}<button type=\"submit\">{}</button></form>",
        esc(button)
    )
}

pub fn table(head: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = String::from("<table><tr>");
    for h in head {
        out.push_str(&format!("<th>{h}</th>"));
    }
    out.push_str("</tr>");
    for row in rows {
        out.push_str("<tr>");
        for cell in row {
            out.push_str(&format!("<td>{cell}</td>"));
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
    out
}
