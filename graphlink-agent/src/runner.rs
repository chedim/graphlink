//! How an agent runner is invoked, and how what it prints becomes messages. Pure: no process, no clock. A turn is ONE process (`claude -p ...` or `opencode run ...`); a follow-up is the next process
//! on the same session, so a chat is its session and nothing here keeps a process between turns.
use serde_json::Value as J;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Runner { Claude, Opencode }

impl Runner {
    pub fn parse(name: &str) -> Result<Runner, String> {
        match name { "claude" => Ok(Runner::Claude), "opencode" => Ok(Runner::Opencode), other => Err(format!("unknown runner {other:?}: the runners are claude and opencode")) }
    }
    pub fn name(self) -> &'static str { match self { Runner::Claude => "claude", Runner::Opencode => "opencode" } }
}

/// What the owner of a session chose for it: the runner, and the options passed through to it as they are (the peer decides nothing about permissions: none are added unless asked).
#[derive(Clone, Debug, PartialEq)]
pub struct Opts { pub runner: Runner, pub model: Option<String>, pub permission_mode: Option<String>, pub extra: Vec<String> }

/// The argv of one turn: the message is ONE word (never a shell line); `session` resumes the chat the runner already holds.
pub fn argv(o: &Opts, text: &str, session: Option<&str>) -> Result<Vec<String>, String> {
    if text.trim().is_empty() { return Err("a message needs some text".into()); }
    let mut a: Vec<String> = Vec::new();
    match o.runner {
        Runner::Claude => {
            a.extend(["claude", "-p"].map(String::from)); a.push(text.to_string());
            a.extend(["--output-format", "stream-json", "--verbose"].map(String::from));
            if let Some(s) = session { a.extend(["--resume".into(), s.to_string()]); }
            if let Some(m) = &o.model { a.extend(["--model".into(), m.clone()]); }
            if let Some(p) = &o.permission_mode { a.extend(["--permission-mode".into(), p.clone()]); }
        }
        Runner::Opencode => {
            a.extend(["opencode", "run"].map(String::from));
            a.extend(["--format", "json"].map(String::from));
            if let Some(s) = session { a.extend(["-s".into(), s.to_string()]); }
            if let Some(m) = &o.model { a.extend(["-m".into(), m.clone()]); }
            a.push(text.to_string());
        }
    }
    a.extend(o.extra.iter().cloned());
    Ok(a)
}

/// What one line of a runner's output says.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// the session the runner holds this chat in (a follow-up resumes it)
    Session(String),
    /// one message: `role` (assistant, user), `kind` (text, tool_use, tool_result), its words
    Message { role: String, kind: String, text: String },
    /// the end of the turn: whether it went well, and its final words (or why not)
    Result { ok: bool, text: String },
}

/// The events of one output line; a line that is not an event (empty, not JSON, a kind not known) says nothing.
pub fn parse_line(r: Runner, line: &str) -> Vec<Event> {
    let line = line.trim();
    if !line.starts_with('{') { return vec![]; }
    let Ok(v) = serde_json::from_str::<J>(line) else { return vec![] };
    match r { Runner::Claude => claude(&v), Runner::Opencode => opencode(&v) }
}

fn text_of(v: &J) -> String {
    match v { J::String(s) => s.clone(), J::Array(a) => a.iter().filter_map(|p| p["text"].as_str().map(String::from).or_else(|| p.as_str().map(String::from))).collect::<Vec<_>>().join("\n"), J::Null => String::new(), other => other.to_string() }
}

fn claude(v: &J) -> Vec<Event> {
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "init" => v["session_id"].as_str().map(|s| vec![Event::Session(s.to_string())]).unwrap_or_default(),
        Some(role @ ("assistant" | "user")) => {
            let Some(parts) = v["message"]["content"].as_array() else { return vec![] };
            parts.iter().filter_map(|p| match p["type"].as_str() {
                Some("text") => Some(Event::Message { role: role.into(), kind: "text".into(), text: p["text"].as_str().unwrap_or("").to_string() }),
                Some("tool_use") => Some(Event::Message { role: role.into(), kind: "tool_use".into(), text: format!("{} {}", p["name"].as_str().unwrap_or("?"), p["input"]) }),
                Some("tool_result") => Some(Event::Message { role: role.into(), kind: "tool_result".into(), text: text_of(&p["content"]) }),
                _ => None,
            }).collect()
        }
        Some("result") => {
            let ok = v["is_error"] != true && v["subtype"] == "success";
            let text = match v["result"].as_str() { Some(t) if !t.is_empty() => t.to_string(), _ => format!("the turn ended: {}", v["subtype"].as_str().unwrap_or("without a result")) };
            vec![Event::Result { ok, text }]
        }
        _ => vec![],
    }
}

/// opencode's `--format json` events. UNVERIFIED against a real run: the shapes below are the ones its documentation shows (a `text` part, a session id on every event, an `error`).
fn opencode(v: &J) -> Vec<Event> {
    let mut out = vec![];
    if let Some(s) = v["sessionID"].as_str() { out.push(Event::Session(s.to_string())); }
    match v["type"].as_str() {
        Some("text") => { if let Some(t) = v["part"]["text"].as_str() { out.push(Event::Message { role: "assistant".into(), kind: "text".into(), text: t.to_string() }); } }
        Some("error") => out.push(Event::Result { ok: false, text: text_of(&v["error"]["data"]["message"]).trim().to_string() }),
        _ => {}
    }
    out
}
