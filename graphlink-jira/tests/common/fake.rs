//! A fake Jira: a local HTTP server that answers the shapes of REST v2 the peer uses, and keeps what it was asked.
use serde_json::{json, Value as J};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

pub const KEY: &str = "testkey";
pub const EMAIL: &str = "me@example.com";
/// `Basic base64(EMAIL:KEY)`
const AUTH: &str = "Basic bWVAZXhhbXBsZS5jb206dGVzdGtleQ==";

#[derive(Clone, Debug)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub body: J,
    pub auth: String,
}

/// How the fake misbehaves.
#[derive(Clone, Debug)]
pub enum Mode {
    Normal,
    /// every request is answered with this 3xx, pointing at the same path under this base URL
    Redirect(u16, String),
    /// requests are read and kept, never answered
    Hang,
    /// every request is answered with this status and a text that repeats the authorization header and the key
    Echo(u16),
}

pub struct Fake {
    pub url: String,
    pub log: Arc<Mutex<Vec<Req>>>,
    pub issues: Arc<Mutex<J>>,
    pub mode: Arc<Mutex<Mode>>,
}

fn issue(key: &str, summary: &str, status: &str) -> J {
    json!({"key": key, "fields": {"summary": summary, "description": "the boat leaks", "status": {"name": status}, "issuetype": {"name": "Bug"}, "priority": {"name": "High"},
        "assignee": {"displayName": "Ann Lee"}, "reporter": {"displayName": "Bo Kim"}, "labels": ["sea"], "created": "2026-12-01T10:00:00.000+0000", "updated": "2026-12-02T10:00:00.000+0000",
        "comment": {"comments": [{"id": "9", "author": {"displayName": "Bo Kim"}, "created": "2026-12-01T11:00:00.000+0000", "body": "first"}]}}})
}

impl Fake {
    pub fn start() -> Fake {
        Fake::start_on("127.0.0.1:0")
    }
    pub fn start_on(addr: &str) -> Fake {
        let l = TcpListener::bind(addr).unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let log: Arc<Mutex<Vec<Req>>> = Arc::new(Mutex::new(vec![]));
        let issues = Arc::new(Mutex::new(
            json!({"ABC-1": issue("ABC-1", "Fix the boat", "Open")}),
        ));
        let mode = Arc::new(Mutex::new(Mode::Normal));
        let (lg, is, md) = (log.clone(), issues.clone(), mode.clone());
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { continue };
                let (lg, is, md) = (lg.clone(), is.clone(), md.clone());
                std::thread::spawn(move || {
                    let mut buf = vec![];
                    let mut chunk = [0u8; 4096];
                    let (head_end, len) = loop {
                        let n = s.read(&mut chunk).unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(e) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..e]).to_lowercase();
                            let len = head
                                .lines()
                                .find_map(|l| {
                                    l.strip_prefix("content-length:")
                                        .and_then(|v| v.trim().parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            break (e + 4, len);
                        }
                    };
                    while buf.len() < head_end + len {
                        let n = s.read(&mut chunk).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let mut first = head.lines().next().unwrap_or("").split_whitespace();
                    let (method, path) = (
                        first.next().unwrap_or("").to_string(),
                        first.next().unwrap_or("").to_string(),
                    );
                    let auth = head
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .starts_with("authorization:")
                                .then(|| l.splitn(2, ':').nth(1).unwrap_or("").trim().to_string())
                        })
                        .unwrap_or_default();
                    let body: J =
                        serde_json::from_slice(&buf[head_end..head_end + len]).unwrap_or(J::Null);
                    let req = Req {
                        method,
                        path,
                        body,
                        auth,
                    };
                    lg.lock().unwrap().push(req.clone());
                    let mode = md.lock().unwrap().clone();
                    let mut extra = String::new();
                    let (status, text) = match mode {
                        Mode::Normal => {
                            let (status, out) = route(&req, &is);
                            (status, out.to_string())
                        }
                        Mode::Redirect(status, base) => {
                            extra = format!("Location: {base}{}\r\n", req.path);
                            (status, String::new())
                        }
                        Mode::Hang => {
                            std::thread::sleep(std::time::Duration::from_secs(60));
                            return;
                        }
                        Mode::Echo(status) => (status, echo(status, &req)),
                    };
                    let _ = write!(s, "HTTP/1.1 {status} X\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
                });
            }
        });
        Fake {
            url,
            log,
            issues,
            mode,
        }
    }
    pub fn requests(&self) -> Vec<Req> {
        self.log.lock().unwrap().clone()
    }
    pub fn set_mode(&self, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
    }
    /// somebody else changes an issue in Jira
    pub fn change(&self, key: &str, field: &str, v: J) {
        self.issues.lock().unwrap()[key]["fields"][field] = v;
    }
}

/// 200: a user name; 500: text that is not JSON; else Jira's error shape.
fn echo(status: u16, r: &Req) -> String {
    let said = format!("rejected {} with key {KEY}", r.auth);
    match status {
        200 => json!({"displayName": said}).to_string(),
        500 => said,
        _ => json!({"errorMessages": [said]}).to_string(),
    }
}

fn route(r: &Req, issues: &Arc<Mutex<J>>) -> (u16, J) {
    if r.auth != AUTH {
        return (401, json!({"errorMessages": ["You are not authenticated"]}));
    }
    let (path, query) = r.path.split_once('?').unwrap_or((&r.path, ""));
    let mut is = issues.lock().unwrap();
    if path == "/rest/api/2/myself" {
        return (200, json!({"displayName": "Test User"}));
    }
    if path == "/rest/api/2/search" {
        return (
            410,
            json!({"errorMessages": ["The requested API has been removed."]}),
        );
    }
    if path == "/rest/api/2/search/jql" {
        let get = |name: &str| {
            query
                .split('&')
                .find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
                .unwrap_or("")
                .replace("%20", " ")
                .replace("%3D", "=")
                .replace('+', " ")
        };
        let max = get("maxResults").parse::<usize>().unwrap_or(50);
        let all: Vec<String> = if get("jql").contains("project = ABC") {
            is.as_object().unwrap().keys().cloned().collect()
        } else {
            vec![]
        };
        let with_key = get("fields").contains("key");
        let issues: Vec<J> = all
            .iter()
            .take(max)
            .map(|k| {
                if with_key {
                    json!({"key": k})
                } else {
                    json!({"id": "1000"})
                }
            })
            .collect();
        return (200, json!({"issues": issues, "isLast": all.len() <= max}));
    }
    let Some(rest) = path.strip_prefix("/rest/api/2/issue/") else {
        return (404, json!({"errorMessages": ["no route"]}));
    };
    let (key, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if is.get(key).is_none() {
        return (404, json!({"errorMessages": ["Issue Does Not Exist"]}));
    }
    match (r.method.as_str(), tail) {
        ("GET", "") => (200, is[key].clone()),
        ("PUT", "") => {
            for (k, v) in r.body["fields"].as_object().cloned().unwrap_or_default() {
                is[key]["fields"][k.as_str()] = v;
            }
            (204, J::Null)
        }
        ("GET", "transitions") => (
            200,
            json!({"transitions": [{"id": "11", "to": {"name": "In Progress"}}, {"id": "21", "to": {"name": "Done"}}]}),
        ),
        ("POST", "transitions") => {
            let to = match r.body["transition"]["id"].as_str() {
                Some("11") => "In Progress",
                Some("21") => "Done",
                _ => return (400, json!({"errorMessages": ["bad transition"]})),
            };
            is[key]["fields"]["status"] = json!({"name": to});
            (204, J::Null)
        }
        ("POST", "comment") => {
            let c = json!({"id": "10", "author": {"displayName": "Test User"}, "created": "2026-12-03T10:00:00.000+0000", "body": r.body["body"]});
            is[key]["fields"]["comment"]["comments"]
                .as_array_mut()
                .unwrap()
                .push(c.clone());
            (201, c)
        }
        _ => (404, json!({"errorMessages": ["no route"]})),
    }
}
