//! The model call, made by the system `curl` (no HTTP library). The key and every header go in curl's configuration on
//! its STDIN, never in its argv; the body goes in a folder only this process can read. Copied from graphlink-react.
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

pub enum Ev { Out(String), Err(String), Closed }

pub const STATUS_MARK: &str = "glstatus:";

fn quoted(v: &str) -> String {
    let mut o = String::from("\"");
    for c in v.chars() { match c { '\\' => o.push_str("\\\\"), '"' => o.push_str("\\\""), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"), c => o.push(c) } }
    o.push('"');
    o
}

pub fn curl_config(url: &str, key: Option<&str>, body_file: &str) -> String {
    let mut c = String::new();
    c.push_str(&format!("url = {}\nrequest = \"POST\"\n", quoted(url)));
    c.push_str("header = \"Content-Type: application/json\"\nheader = \"Accept: text/event-stream\"\nheader = \"Expect:\"\n");
    c.push_str("header = \"HTTP-Referer: https://chedim.github.io/babyseat/\"\nheader = \"X-Title: babyseat\"\n");
    if let Some(k) = key { c.push_str(&format!("header = {}\n", quoted(&format!("Authorization: Bearer {k}")))); }
    c.push_str(&format!("data-binary = {}\n", quoted(&format!("@{body_file}"))));
    c.push_str("connect-timeout = 15\n");
    c.push_str(&format!("write-out = {}\n", quoted(&format!("\n{STATUS_MARK}%{{http_code}}\n"))));
    c
}

fn pump<R: std::io::Read + Send + 'static>(r: R, tx: Sender<Ev>, wrap: fn(String) -> Ev) {
    std::thread::spawn(move || {
        let mut r = BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => { if tx.send(wrap(String::from_utf8_lossy(&buf).trim_end().to_string())).is_err() { return; } }
            }
        }
        let _ = tx.send(Ev::Closed);
    });
}

static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub struct Run { pub child: Child, pub rx: Receiver<Ev>, dir: PathBuf }

impl Run {
    pub fn spawn(curl_bin: &str, url: &str, key: Option<&str>, body: &str) -> Result<Run, String> {
        let dir = std::env::temp_dir().join(format!("glg-{}-{}", std::process::id(), COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        let fail = |e: String| { let _ = std::fs::remove_dir_all(&dir); e };
        let file = dir.join("body");
        let file_s = file.to_string_lossy().to_string();
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).and_then(|mut f| f.write_all(body.as_bytes())).map_err(|e| fail(format!("cannot write the body: {e}")))?;
        let mut child = Command::new(curl_bin).args(["--silent", "--show-error", "--no-buffer", "-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|e| fail(format!("cannot start {curl_bin}: {e}")))?;
        {
            let mut stdin = child.stdin.take().expect("piped");
            let _ = stdin.write_all(curl_config(url, key, &file_s).as_bytes());
        }
        let (tx, rx) = channel();
        pump(child.stdout.take().expect("piped"), tx.clone(), Ev::Out);
        pump(child.stderr.take().expect("piped"), tx, Ev::Err);
        Ok(Run { child, rx, dir })
    }

    /// SIGTERM, never SIGKILL.
    pub fn term(&self) { unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM); } }
}

impl Drop for Run { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }

#[cfg(test)]
mod tests {
    use super::curl_config;
    #[test]
    fn a_call_has_no_total_time_limit_only_a_connect_limit() {
        // a long answer (a 16 KB pack written back) takes minutes on a busy machine; `max-time = 300` cut the stream mid-argument and the write arrived as truncated JSON (2026-12-16)
        let c = curl_config("http://127.0.0.1:8089/v1/chat/completions", None, "/tmp/b");
        assert!(!c.contains("max-time"), "{c}");
        assert!(c.contains("connect-timeout"), "a connection that never opens still fails: {c}");
    }
    #[test]
    fn the_call_identifies_the_app_to_the_endpoint() {
        let c = curl_config("https://openrouter.ai/api/v1/chat/completions", Some("k"), "/tmp/b");
        assert!(c.contains("header = \"X-Title: babyseat\""), "{c}");
        assert!(c.contains("Authorization: Bearer k"), "the key still goes in the config: {c}");
    }
}
