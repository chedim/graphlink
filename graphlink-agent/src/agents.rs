//! The agents, their chats and their messages. `Agent:<name>` is a runner (claude, opencode) working in a repo folder; it holds numbered chats `Chat:<name>:<n>`, each a session of the runner, and
//! the chat holds numbered messages `Message:<name>:<n>:<m>` (what was asked, what the runner said, the tools it used). A write starts a turn: ONE process of the runner (never a shell line) whose
//! output lines are read as they come; a follow-up is the next process on the same session. Sans-I/O: the program calls `poll` and publishes `nodes`.
use crate::runner::{argv, parse_line, Event, Opts, Runner};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

/// The programs of the two runners (the owner's paths; the names alone when found on PATH).
#[derive(Clone, Debug)]
pub struct Bins { pub claude: String, pub opencode: String }

/// One entity, as the bridge publishes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Node { pub eid: String, pub props: Vec<(String, J)> }

struct Running { child: Child, rx: Receiver<Option<String>>, err: Arc<Mutex<String>>, eof: bool, stopped: bool, result: Option<(bool, String)> }

struct Chat { status: &'static str, session: Option<String>, last: Option<String>, error: Option<String>, turns: u32, messages: Vec<(String, String, String)>, run: Option<Running> }

struct Agent { opts: Opts, repo: String, chats: BTreeMap<u32, Chat> }

pub struct Agents { bins: Bins, agents: BTreeMap<String, Agent> }

const VERBS: &str = "start {runner, repo, text, model?, permission_mode?, extra?}, send {chat, text}, stop {chat}";

impl Agents {
    pub fn new(bins: Bins) -> Agents { Agents { bins, agents: BTreeMap::new() } }

    /// A forwarded write to `Agent:<name>.<verb>`: `None` is accepted, `Some(why)` the refusal in words.
    pub fn exec(&mut self, name: &str, verb: &str, value: &J, _now: f64) -> Option<String> {
        let r = match verb { "start" => self.start(name, value), "send" => self.send(name, value), "stop" => self.stop(name, value), other => Err(format!("Agent {name}: .{other} is not writable; the verbs are {VERBS}")) };
        r.err()
    }

    fn start(&mut self, name: &str, v: &J) -> Result<(), String> {
        let runner = Runner::parse(v["runner"].as_str().unwrap_or(""))?;
        let repo = v["repo"].as_str().unwrap_or("");
        if !std::path::Path::new(repo).is_dir() { return Err(format!("the repo folder {repo} is not a folder on this host")); }
        let text = v["text"].as_str().unwrap_or("");
        if text.trim().is_empty() { return Err("start needs a text: the first message of the chat".into()); }
        let opts = Opts { runner, model: v["model"].as_str().map(String::from), permission_mode: v["permission_mode"].as_str().map(String::from), extra: v["extra"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
        let a = self.agents.entry(name.to_string()).or_insert_with(|| Agent { opts: opts.clone(), repo: repo.to_string(), chats: BTreeMap::new() });
        if a.chats.values().any(|c| c.run.is_some()) && (a.opts != opts || a.repo != repo) { return Err(format!("Agent {name} is running: stop it before starting it with other options")); }
        a.opts = opts; a.repo = repo.to_string();
        let id = a.chats.keys().next_back().map(|n| n + 1).unwrap_or(1);
        a.chats.insert(id, Chat { status: "idle", session: None, last: None, error: None, turns: 0, messages: vec![], run: None });
        let (bins, repo) = (self.bins.clone(), repo.to_string());
        let a = self.agents.get_mut(name).unwrap();
        if let Err(e) = turn(&bins, &a.opts, &repo, a.chats.get_mut(&id).unwrap(), text) { a.chats.remove(&id); if a.chats.is_empty() { self.agents.remove(name); } return Err(e); }
        Ok(())
    }

    fn send(&mut self, name: &str, v: &J) -> Result<(), String> {
        let n = v["chat"].as_u64().unwrap_or(0) as u32;
        let text = v["text"].as_str().unwrap_or("");
        let bins = self.bins.clone();
        let a = self.agents.get_mut(name).ok_or_else(|| format!("no chat {n}: there is no Agent {name}"))?;
        let repo = a.repo.clone();
        let chat = a.chats.get_mut(&n).ok_or_else(|| format!("no chat {n} of Agent {name}"))?;
        if chat.run.is_some() { return Err(format!("chat {n} is running: one turn at a time; stop it or wait for its answer")); }
        turn(&bins, &a.opts, &repo, chat, text)
    }

    fn stop(&mut self, name: &str, v: &J) -> Result<(), String> {
        let n = v["chat"].as_u64().unwrap_or(0) as u32;
        let chat = self.agents.get_mut(name).and_then(|a| a.chats.get_mut(&n)).ok_or_else(|| format!("no chat {n} of Agent {name}"))?;
        match chat.run.as_mut() { Some(r) => { r.stopped = true; unsafe { libc::kill(-(r.child.id() as i32), libc::SIGKILL); } Ok(()) } None => Err(format!("chat {n} is not running")) }
    }

    /// Reads what the running turns printed, and settles the ones that ended.
    pub fn poll(&mut self, _now: f64) {
        for a in self.agents.values_mut() {
            for chat in a.chats.values_mut() {
                let Some(run) = chat.run.as_mut() else { continue };
                let mut lines = vec![];
                while let Ok(l) = run.rx.try_recv() { match l { Some(l) => lines.push(l), None => run.eof = true } }
                for l in lines {
                    for e in parse_line(a.opts.runner, &l) {
                        match e {
                            Event::Session(s) => chat.session = Some(s),
                            Event::Message { role, kind, text } => chat.messages.push((role, kind, text)),
                            Event::Result { ok, text } => run.result = Some((ok, text)),
                        }
                    }
                }
                if run.eof {
                    let rc = run.child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
                    let said = run.err.lock().unwrap_or_else(|e| e.into_inner()).trim().to_string();
                    let (stopped, result) = (run.stopped, run.result.take());
                    chat.run = None;
                    match (stopped, result) {
                        (true, _) => chat.status = "stopped",
                        (false, Some((true, t))) if rc == 0 => { chat.status = "idle"; chat.last = Some(t); }
                        (false, other) => {
                            chat.status = "failed";
                            let why = other.map(|(_, t)| t).unwrap_or_default();
                            chat.error = Some(format!("the runner ended with code {rc}. {why} {said}").split_whitespace().collect::<Vec<_>>().join(" "));
                        }
                    }
                }
            }
        }
    }

    /// The entities now, in namespace `ns`.
    pub fn nodes(&self, ns: &str) -> Vec<Node> {
        let mut out = vec![];
        for (name, path) in [("claude", &self.bins.claude), ("opencode", &self.bins.opencode)] {
            out.push(Node { eid: format!("{ns}::Runner:{name}"), props: vec![("found".into(), json!(found(path))), ("path".into(), json!(path))] });
        }
        for (name, a) in &self.agents {
            let running = a.chats.values().any(|c| c.run.is_some());
            out.push(Node { eid: format!("{ns}::Agent:{name}"), props: vec![("runner".into(), json!(a.opts.runner.name())), ("repo".into(), json!(a.repo)), ("status".into(), json!(if running { "running" } else { "idle" })), ("chats".into(), json!(a.chats.len()))] });
            for (n, c) in &a.chats {
                let mut p = vec![("agent".to_string(), json!(name)), ("status".into(), json!(c.status)), ("turns".into(), json!(c.turns)), ("messages".into(), json!(c.messages.len()))];
                if let Some(s) = &c.session { p.push(("session".into(), json!(s))); }
                if let Some(s) = &c.last { p.push(("last".into(), json!(s))); }
                if let Some(s) = &c.error { p.push(("error".into(), json!(s))); }
                out.push(Node { eid: format!("{ns}::Chat:{name}:{n}"), props: p });
                for (i, (role, kind, text)) in c.messages.iter().enumerate() {
                    out.push(Node { eid: format!("{ns}::Message:{name}:{n}:{}", i + 1), props: vec![("role".into(), json!(role)), ("kind".into(), json!(kind)), ("text".into(), json!(text))] });
                }
            }
        }
        out
    }
}

/// One turn: the asked words become the next message, and a process of the runner starts on the chat's session.
fn turn(bins: &Bins, o: &Opts, repo: &str, chat: &mut Chat, text: &str) -> Result<(), String> {
    let mut a = argv(o, text, chat.session.as_deref())?;
    a[0] = match o.runner { Runner::Claude => bins.claude.clone(), Runner::Opencode => bins.opencode.clone() };
    let mut child = Command::new(&a[0]).args(&a[1..]).current_dir(repo).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn().map_err(|e| format!("cannot start {}: {e}", a[0]))?;
    let (tx, rx) = channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || { for l in BufReader::new(out).lines().map_while(Result::ok) { if tx.send(Some(l)).is_err() { return; } } let _ = tx.send(None); });
    let err = Arc::new(Mutex::new(String::new()));
    let (sink, mut e) = (err.clone(), child.stderr.take().unwrap());
    std::thread::spawn(move || { let mut s = String::new(); let _ = e.read_to_string(&mut s); *sink.lock().unwrap_or_else(|x| x.into_inner()) = s; });
    chat.messages.push(("user".into(), "text".into(), text.to_string()));
    chat.turns += 1; chat.status = "running"; chat.error = None;
    chat.run = Some(Running { child, rx, err, eof: false, stopped: false, result: None });
    Ok(())
}

/// Whether a runner's program is there: a path is a file that exists, a bare name is looked up on PATH.
fn found(program: &str) -> bool {
    if program.contains('/') { return std::path::Path::new(program).is_file(); }
    std::env::var_os("PATH").map(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file())).unwrap_or(false)
}
