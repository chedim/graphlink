//! The HTTP/1.1 client of a Fetch entity, a port of cliffvm's `src/fetch.rs` (http and https; the same request props, the same framing, the same refusals of a cut body) without the engine's Store: the pieces of a stream go to a callback.
use serde_json::{json, Map, Value as J};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// What replaces a secret where the server prints it back.
const MASK: &str = "***";

/// The connection, plain or TLS; a TLS peer that drops the socket without close_notify reads as a plain end of stream (cliffvm's `Tls`).
trait Conn: Read + Write {}
impl<T: Read + Write> Conn for T {}
struct Tls(rustls::StreamOwned<rustls::ClientConnection, TcpStream>);
impl Read for Tls {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self.0.read(b) { Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(0), r => r }
    }
}
impl Write for Tls {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.0.write(b) }
    fn flush(&mut self) -> std::io::Result<()> { self.0.flush() }
}

/// The client config: the webpki roots plus `ca_pem` (cliffvm's `tls_config`).
fn tls_config(ca_pem: Option<&str>) -> Result<std::sync::Arc<rustls::ClientConfig>, String> {
    use rustls::pki_types::{pem::PemObject, CertificateDer};
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(pem) = ca_pem {
        let mut n = 0;
        for der in CertificateDer::pem_slice_iter(pem.as_bytes()) {
            roots.add(der.map_err(|e| format!("ca_pem: {e}"))?).map_err(|e| format!("ca_pem: {e}"))?;
            n += 1;
        }
        if n == 0 { return Err("ca_pem holds no certificate".into()); }
    }
    let cfg = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions().map_err(|e| format!("tls: {e}"))?
        .with_root_certificates(roots).with_no_client_auth();
    Ok(std::sync::Arc::new(cfg))
}

/// TLS over `tcp`; the handshake is finished here so its failure is named (cliffvm's `handshake`).
fn handshake(tcp: TcpStream, host: &str, cfg: std::sync::Arc<rustls::ClientConfig>) -> Result<Box<dyn Conn>, String> {
    use rustls::pki_types::ServerName;
    let name = ServerName::try_from(host.to_string()).map_err(|e| format!("tls server name {host:?}: {e}"))?;
    let conn = rustls::ClientConnection::new(cfg, name).map_err(|e| format!("tls: {e}"))?;
    let mut st = rustls::StreamOwned::new(conn, tcp);
    while st.conn.is_handshaking() {
        st.conn.complete_io(&mut st.sock).map_err(|e| format!("tls handshake {host}: {e}"))?;
    }
    Ok(Box::new(Tls(st)))
}

pub struct Response { pub head: String, pub http_status: i64, pub headers: Map<String, J>, pub body: Option<String>, pub final_url: String, pub links: Option<Vec<J>> }

/// How a body is given (`as`).
#[derive(Clone, Copy, PartialEq)]
enum As { Raw, Text, Markdown }

/// An html body as text (html2text, laid out without a width: one line per block) or markdown (htmd); the `<a href>`s as {text, url}, absolute against `base`.
fn convert(html: &str, mode: As, base: &str) -> Result<(String, Vec<J>), String> {
    let body = match mode {
        As::Markdown => htmd::HtmlToMarkdown::builder().skip_tags(vec!["script", "style", "head"]).build().convert(html).map_err(|e| format!("as markdown: {e}"))?,
        _ => html2text::config::plain_no_decorate().no_link_wrapping().string_from_read(html.as_bytes(), usize::MAX / 4).map_err(|e| format!("as text: {e}"))?,
    };
    let doc = scraper::Html::parse_document(html);
    let sel = scraper::Selector::parse("a[href]").map_err(|e| format!("links: {e:?}"))?;
    let base = url::Url::parse(base).ok();
    let mut links = vec![];
    for a in doc.select(&sel) {
        let href = a.value().attr("href").unwrap_or("").trim();
        if href.is_empty() || href.starts_with('#') { continue; }
        let Some(u) = base.as_ref().and_then(|b| b.join(href).ok()) else { continue };
        if !matches!(u.scheme(), "http" | "https") { continue; }
        let text = a.text().collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
        links.push(json!({"text": text, "url": u.as_str()}));
    }
    Ok((body, links))
}

/// `http(s)://host[:port]/path?query` -> (tls, host, port, path+query)
fn parse(url: &str) -> Result<(bool, String, u16, String), String> {
    let (tls, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(r), _) => (true, r), (_, Some(r)) => (false, r), _ => return Err(format!("not an http url: {url:?}")),
    };
    let (hostport, path) = match rest.find('/') { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "/") };
    if hostport.is_empty() || hostport.contains(' ') { return Err(format!("not a url: {url:?}")); }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (h.trim_matches(|c| c == '[' || c == ']').to_string(), p.parse::<u16>().map_err(|_| format!("bad port in {url:?}"))?),
        _ => (hostport.to_string(), if tls { 443 } else { 80 }),
    };
    Ok((tls, host, port, path.to_string()))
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

/// What may leave `held` now: every secret in it is masked; the tail that could be the start of a secret the next piece completes stays held (`all` releases it: the end). (cliffvm's `release`.)
fn release(held: &mut String, secrets: &[String], all: bool) -> String {
    if secrets.is_empty() { return std::mem::take(held); }
    let masked = secrets.iter().fold(std::mem::take(held), |t, s| t.replace(s.as_str(), MASK));
    if all { return masked; }
    let max = secrets.iter().map(|s| s.len()).max().unwrap_or(0);
    let keep = (1..max.min(masked.len() + 1)).rev().find(|k| masked.is_char_boundary(masked.len() - k) && secrets.iter().any(|s| s.as_bytes().starts_with(&masked.as_bytes()[masked.len() - k..]))).unwrap_or(0);
    let cut = masked.len() - keep;
    *held = masked[cut..].to_string();
    masked[..cut].to_string()
}

/// Makes the request `req` ({url, method?, headers?, body?, stream?, lines?, keep?, bearer_env?, timeout_s?}). With `stream` each piece of text goes to `on_chunk` as it is read. Err is the reason of a failure.
pub fn request(req: &J, on_chunk: &mut dyn FnMut(&str)) -> Result<Response, String> { request_with(req, None, on_chunk) }

/// `request`, with a bearer value the caller already holds (a secret read from the vault at this moment): sent as `Authorization: Bearer`, masked in everything read back; `bearer_env` is not used then.
pub fn request_with(req: &J, bearer_value: Option<String>, on_chunk: &mut dyn FnMut(&str)) -> Result<Response, String> {
    let url = req.get("url").and_then(J::as_str).unwrap_or("");
    let (tls, host, port, path) = parse(url)?;
    let mode = match req.get("as") { None | Some(J::Null) => As::Raw, Some(J::String(m)) if m == "raw" => As::Raw, Some(J::String(m)) if m == "text" => As::Text, Some(J::String(m)) if m == "markdown" => As::Markdown, Some(_) => return Err("as must be text, markdown or raw".into()) };
    // the request's own opt-in: with no `timeout_s` nothing is cut short
    let timeout: Option<Duration> = match req.get("timeout_s") { None | Some(J::Null) => None, Some(v) => Some(Duration::from_secs_f64(v.as_f64().filter(|t| *t > 0.0).ok_or("timeout_s must be a number of seconds above zero")?)) };
    let tls_cfg = if tls {
        let ca = match req.get("ca_pem") { None | Some(J::Null) => None, Some(J::String(p)) => Some(p.as_str()), Some(_) => return Err("ca_pem must be PEM text".into()) };
        Some(tls_config(ca)?)
    } else { None };
    let stream = req.get("stream").and_then(J::as_bool).unwrap_or(false);
    let by_lines = stream && req.get("lines").and_then(J::as_bool).unwrap_or(false);
    let keep = stream && req.get("keep").and_then(J::as_bool).unwrap_or(false);
    let mut secrets: Vec<String> = Vec::new();
    let bearer: Option<String> = match req.get("bearer_env") {
        _ if bearer_value.is_some() => { secrets.extend(bearer_value.clone()); bearer_value }
        None | Some(J::Null) => None,
        Some(J::String(var)) => match std::env::var(var) {
            Ok(v) if !v.is_empty() => { secrets.push(v.clone()); Some(v) }
            _ => return Err(format!("environment variable {var} is not set (for Authorization)")),
        },
        Some(_) => return Err("bearer_env must name an environment variable".into()),
    };
    let addr = (host.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| format!("connect {host}:{port}: cannot resolve"))?;
    let tcp = match timeout { Some(t) => TcpStream::connect_timeout(&addr, t), None => TcpStream::connect(addr) }.map_err(|e| format!("connect {host}:{port}: {e}"))?;
    let _ = tcp.set_read_timeout(timeout);
    let _ = tcp.set_write_timeout(timeout);
    let mut s: Box<dyn Conn> = match tls_cfg { Some(cfg) => handshake(tcp, &host, cfg)?, None => Box::new(tcp) };
    let method = req.get("method").and_then(J::as_str).unwrap_or("GET").to_ascii_uppercase();
    let body = req.get("body").map(|b| match b { J::String(t) => t.clone(), other => other.to_string() }).unwrap_or_default();
    let hostport = if port == if tls { 443 } else { 80 } { host.clone() } else { format!("{host}:{port}") };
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
    // bytes -> text pieces, whatever the framing; `lines`: a piece holds whole lines only. A secret cut across two pieces is masked: the tail that could start one is held back until the next piece (the end releases it).
    let mut held = String::new();
    let mut feed = |bytes: &[u8], pending: &mut Vec<u8>, held: &mut String, body_out: &mut String, whole: &mut String| {
        pending.extend_from_slice(bytes);
        held.push_str(&take_text(pending));
        let t = release(held, &secrets, false);
        let mut emit = |text: String| {
            if text.is_empty() { return; }
            if stream { on_chunk(&text); }
            if !stream || keep { body_out.push_str(&text); }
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
                feed(&data, &mut pending, &mut held, &mut body_out, &mut whole);
            }
            match s.read(&mut chunk) { Ok(0) => break, Ok(n) => inbuf.extend_from_slice(&chunk[..n]), Err(e) => return Err(format!("read: {e}")) }
        }
    } else {
        if !rest.is_empty() { total += rest.len(); feed(&rest, &mut pending, &mut held, &mut body_out, &mut whole); }
        loop {
            if let Some(w) = want { if total >= w { break; } }
            match s.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => { total += n; feed(&chunk[..n], &mut pending, &mut held, &mut body_out, &mut whole); }
                Err(e) => { if stream || total == 0 { return Err(format!("read: {e}")); } break; }
            }
        }
    }
    // a body cut short is a failure, never a quiet end
    if !terminated { return Err("response truncated: the chunked body ended without its last chunk".into()); }
    if let Some(w) = want.filter(|w| total < *w) { return Err(format!("response truncated: got {total} of {w} bytes")); }
    if !pending.is_empty() { held.push_str(&String::from_utf8_lossy(&pending)); }
    whole.push_str(&release(&mut held, &secrets, true));
    if !whole.is_empty() {
        if stream { on_chunk(&whole); }
        if !stream || keep { body_out.push_str(&whole); }
    }
    let is_html = headers.get("content-type").and_then(J::as_str).map(|c| { let c = c.to_ascii_lowercase(); c.contains("text/html") || c.contains("application/xhtml+xml") }).unwrap_or(false);
    let mut links = None;
    if mode != As::Raw && is_html && (!stream || keep) {
        let (b, l) = convert(&body_out, mode, url)?;
        body_out = b; links = Some(l);
    }
    Ok(Response { head: status_line, http_status, headers, body: if !stream || keep { Some(body_out) } else { None }, final_url: url.to_string(), links })
}
