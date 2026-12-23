//! The HTTP/1.1 client of a Fetch entity, a port of cliffvm's `src/fetch.rs` (plain http; the same request props, the same framing, the same refusals of a cut body) without the engine's Store: the pieces of a stream go to a callback.
use serde_json::{json, Map, Value as J};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// The most body kept (cliffvm's `MAX_BODY`).
const MAX_BODY: usize = 64 * 1024 * 1024;
/// The default time limit of a request, in seconds (cliffvm's default).
const TIMEOUT_S: u64 = 60;
/// A secret shorter than this is not masked (cliffvm's `MIN_SECRET_CHARS`) and is shown as `MASK` otherwise.
const MIN_SECRET_CHARS: usize = 16;
const MASK: &str = "***";

pub struct Response { pub head: String, pub http_status: i64, pub headers: Map<String, J>, pub body: Option<String> }

/// `http://host[:port]/path?query` -> (host, port, path+query)
fn parse(url: &str) -> Result<(String, u16, String), String> {
    if url.starts_with("https://") { return Err("https is not available in this peer (http only)".into()); }
    let rest = url.strip_prefix("http://").ok_or_else(|| format!("not an http url: {url:?}"))?;
    let (hostport, path) = match rest.find('/') { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "/") };
    if hostport.is_empty() || hostport.contains(' ') { return Err(format!("not a url: {url:?}")); }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (h.trim_matches(|c| c == '[' || c == ']').to_string(), p.parse::<u16>().map_err(|_| format!("bad port in {url:?}"))?),
        _ => (hostport.to_string(), 80),
    };
    Ok((host, port, path.to_string()))
}

/// Complete UTF-8 text from a byte buffer, keeping an incomplete trailing sequence for the next piece.
fn take_text(pending: &mut Vec<u8>) -> String {
    match std::str::from_utf8(pending) {
        Ok(s) => { let s = s.to_string(); pending.clear(); s }
        Err(e) => {
            let n = e.valid_up_to();
            let s = String::from_utf8_lossy(&pending[..n]).to_string();
            if let Some(bad) = e.error_len() { pending.drain(..n + bad); return format!("{s}\u{fffd}"); }
            pending.drain(..n);
            s
        }
    }
}

fn mask(t: &str, secrets: &[String]) -> String { secrets.iter().fold(t.to_string(), |t, s| t.replace(s.as_str(), MASK)) }

/// Makes the request `req` ({url, method?, headers?, body?, stream?, lines?, keep?, bearer_env?, timeout_s?}). With `stream` each piece of text goes to `on_chunk` as it is read. Err is the reason of a failure.
pub fn request(req: &J, on_chunk: &mut dyn FnMut(&str)) -> Result<Response, String> {
    let (host, port, path) = parse(req.get("url").and_then(J::as_str).unwrap_or(""))?;
    let timeout = Duration::from_secs(req.get("timeout_s").and_then(J::as_u64).unwrap_or(TIMEOUT_S));
    let stream = req.get("stream").and_then(J::as_bool).unwrap_or(false);
    let by_lines = stream && req.get("lines").and_then(J::as_bool).unwrap_or(false);
    let keep = stream && req.get("keep").and_then(J::as_bool).unwrap_or(false);
    let mut secrets: Vec<String> = Vec::new();
    let bearer: Option<String> = match req.get("bearer_env") {
        None | Some(J::Null) => None,
        Some(J::String(var)) => match std::env::var(var) {
            Ok(v) if !v.is_empty() => { if v.chars().count() >= MIN_SECRET_CHARS { secrets.push(v.clone()); } Some(v) }
            _ => return Err(format!("environment variable {var} is not set (for Authorization)")),
        },
        Some(_) => return Err("bearer_env must name an environment variable".into()),
    };
    let addr = (host.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| format!("connect {host}:{port}: cannot resolve"))?;
    let mut s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("connect {host}:{port}: {e}"))?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    let method = req.get("method").and_then(J::as_str).unwrap_or("GET").to_ascii_uppercase();
    let body = req.get("body").map(|b| match b { J::String(t) => t.clone(), other => other.to_string() }).unwrap_or_default();
    let hostport = if port == 80 { host.clone() } else { format!("{host}:{port}") };
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {hostport}\r\nUser-Agent: graphlink-http\r\nConnection: close\r\nAccept: */*\r\n");
    if let Some(h) = req.get("headers").and_then(J::as_object) {
        for (k, v) in h {
            if k.eq_ignore_ascii_case("host") || k.eq_ignore_ascii_case("content-length") || k.eq_ignore_ascii_case("connection") { continue; }
            if bearer.is_some() && k.eq_ignore_ascii_case("authorization") { continue; }
            let v = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
            if k.contains(['\r', '\n']) || v.contains(['\r', '\n']) { continue; }
            head.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    if let Some(b) = &bearer { head.push_str(&format!("Authorization: Bearer {b}\r\n")); }
    if !body.is_empty() || method == "POST" || method == "PUT" || method == "PATCH" { head.push_str(&format!("Content-Length: {}\r\n", body.len())); }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).and_then(|_| s.flush()).map_err(|e| format!("send: {e}"))?;

    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 16384];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i; }
        match s.read(&mut chunk) { Ok(0) => return Err("connection closed before a response".into()), Ok(n) => buf.extend_from_slice(&chunk[..n]), Err(e) => return Err(format!("read: {e}")) }
    };
    let head_text = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head_text.split("\r\n");
    let status_line = mask(lines.next().unwrap_or(""), &secrets);
    let http_status: i64 = status_line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut headers = Map::new();
    for l in lines { if let Some((k, v)) = l.split_once(':') { headers.insert(k.trim().to_ascii_lowercase(), json!(mask(v.trim(), &secrets))); } }
    let rest: Vec<u8> = buf[head_end + 4..].to_vec();
    let chunked = headers.get("transfer-encoding").and_then(J::as_str).map(|v| v.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
    let want: Option<usize> = headers.get("content-length").and_then(J::as_str).and_then(|v| v.parse().ok());

    let mut body_out = String::new();
    let mut pending: Vec<u8> = Vec::new();
    let mut whole = String::new();
    let mut total = 0usize;
    // bytes -> text pieces, whatever the framing; `lines`: a piece holds whole lines only. A secret cut across two pieces is not masked (the engine holds the tail back; this port does not yet).
    let mut feed = |bytes: &[u8], pending: &mut Vec<u8>, body_out: &mut String, whole: &mut String| {
        pending.extend_from_slice(bytes);
        let t = mask(&take_text(pending), &secrets);
        let mut emit = |text: String| {
            if text.is_empty() { return; }
            if stream { on_chunk(&text); }
            if (!stream || keep) && body_out.len() < MAX_BODY { body_out.push_str(&text); }
        };
        if by_lines { whole.push_str(&t); if let Some(i) = whole.rfind('\n') { let out: String = whole.drain(..=i).collect(); emit(out); } } else { emit(t); }
    };
    let mut terminated = !chunked;
    if chunked {
        let mut inbuf = rest;
        'outer: loop {
            loop {
                let Some(i) = inbuf.windows(2).position(|w| w == b"\r\n") else { break };
                let size = usize::from_str_radix(String::from_utf8_lossy(&inbuf[..i]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
                if size == 0 { terminated = true; break 'outer; }
                if inbuf.len() < i + 2 + size + 2 { break }
                let data = inbuf[i + 2..i + 2 + size].to_vec();
                inbuf.drain(..i + 2 + size + 2);
                total += data.len();
                feed(&data, &mut pending, &mut body_out, &mut whole);
            }
            match s.read(&mut chunk) { Ok(0) => break, Ok(n) => inbuf.extend_from_slice(&chunk[..n]), Err(e) => return Err(format!("read: {e}")) }
        }
    } else {
        if !rest.is_empty() { total += rest.len(); feed(&rest, &mut pending, &mut body_out, &mut whole); }
        loop {
            if let Some(w) = want { if total >= w { break; } }
            match s.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => { total += n; feed(&chunk[..n], &mut pending, &mut body_out, &mut whole); if total > MAX_BODY { break; } }
                Err(e) => { if stream || total == 0 { return Err(format!("read: {e}")); } break; }
            }
        }
    }
    // a body cut short is a failure, never a quiet end
    if !terminated { return Err("response truncated: the chunked body ended without its last chunk".into()); }
    if let Some(w) = want.filter(|w| total < *w) { return Err(format!("response truncated: got {total} of {w} bytes")); }
    if !pending.is_empty() { whole.push_str(&mask(&String::from_utf8_lossy(&pending), &secrets)); }
    if !whole.is_empty() {
        if stream { on_chunk(&whole); }
        if (!stream || keep) && body_out.len() < MAX_BODY { body_out.push_str(&whole); }
    }
    Ok(Response { head: status_line, http_status, headers, body: if !stream || keep { Some(body_out) } else { None } })
}
