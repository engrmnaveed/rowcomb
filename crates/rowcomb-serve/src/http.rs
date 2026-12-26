//! As much HTTP as our own page needs, and not more. Everything has a limit, because any program on this computer can connect.
use std::{
    collections::BTreeMap,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::TcpStream,
    time::Duration,
};

const MOST_HEAD: usize = 16 << 10;
const MOST_BODY: usize = 1 << 20;

#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    /// Names in small letters.
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}
impl Request {
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |s| s)
    }
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.header("cookie").split(';').filter_map(|c| c.trim().split_once('=')).find(|c| c.0 == name).map(|c| c.1)
    }
}

/// Reads one request. `None` if the other side has nothing more to say, and an error with the status if it can't be understood.
pub fn read(from: &mut BufReader<TcpStream>) -> Result<Option<Request>, u16> {
    let mut head = Vec::new();
    loop {
        let before = head.len();
        let n = from.by_ref().take((MOST_HEAD - before) as u64).read_until(b'\n', &mut head).map_err(|_| 408u16)?;
        if n == 0 {
            return if head.is_empty() { Ok(None) } else { Err(400) };
        }
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
        if head.len() >= MOST_HEAD {
            return Err(431);
        }
    }
    let mut fields = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Request::new(&mut fields);
    if !matches!(parsed.parse(&head), Ok(httparse::Status::Complete(_))) {
        return Err(400);
    }
    let target = parsed.path.unwrap_or("/").to_string();
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let mut r = Request { method: parsed.method.unwrap_or("").into(), path: path.into(), ..Request::default() };
    r.query = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.into(), decode(v))).collect();
    for h in parsed.headers.iter() {
        let (name, value) = (h.name.to_ascii_lowercase(), String::from_utf8_lossy(h.value).trim().to_string());
        // Two different values for the same thing are a trick. Our page never sends them.
        if ["host", "origin", "content-length", "cookie", "x-rowcomb"].contains(&name.as_str()) && r.headers.contains_key(&name) {
            return Err(400);
        }
        r.headers.insert(name, value);
    }
    if r.headers.contains_key("transfer-encoding") {
        return Err(411);
    }
    let length: usize = match r.headers.get("content-length") {
        Some(l) => l.parse().map_err(|_| 400u16)?,
        None => 0,
    };
    if length > MOST_BODY {
        return Err(413);
    }
    r.body = vec![0; length];
    from.read_exact(&mut r.body).map_err(|_| 400u16)?;
    Ok(Some(r))
}

fn decode(text: &str) -> String {
    let (mut out, mut from) = (vec![], text.bytes());
    while let Some(b) = from.next() {
        match b {
            b'+' => out.push(b' '),
            b'%' => {
                let pair = [from.next().unwrap_or(b'0'), from.next().unwrap_or(b'0')];
                out.push(std::str::from_utf8(&pair).ok().and_then(|p| u8::from_str_radix(p, 16).ok()).unwrap_or(b'?'));
            }
            b => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub struct Response {
    pub status: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
    pub more: Vec<(&'static str, String)>,
}
impl Response {
    pub fn new(status: u16, kind: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response { status, kind, body: body.into(), more: vec![] }
    }
    pub fn text(status: u16, body: &str) -> Response {
        Response::new(status, "text/plain; charset=utf-8", body)
    }
    pub fn json(status: u16, body: &serde_json::Value) -> Response {
        Response::new(status, "application/json", body.to_string())
    }
}

/// The browser itself keeps the page from loading or sending anything elsewhere, and other pages from using ours.
const PROTECTION: &str = "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\
    X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Resource-Policy: same-origin\r\nCache-Control: no-store\r\n";

pub fn head(status: u16, kind: &str, more: &[(&str, String)]) -> String {
    let word = match status {
        200 => "OK",
        303 => "See Other",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let more: String = more.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    format!("HTTP/1.1 {status} {word}\r\nContent-Type: {kind}\r\n{PROTECTION}{more}")
}

pub fn write(to: &mut TcpStream, r: &Response, only_head: bool) -> std::io::Result<()> {
    let mut out = head(r.status, r.kind, &r.more).into_bytes();
    out.extend_from_slice(format!("Content-Length: {}\r\n\r\n", r.body.len()).as_bytes());
    if !only_head {
        out.extend_from_slice(&r.body);
    }
    to.write_all(&out)
}

pub fn patience(stream: &TcpStream, seconds: u64) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(seconds)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);
}
