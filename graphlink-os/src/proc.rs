//! The Process component: the OS peer's graph of programs (docs/entity-api.md). A `Process:<key>` entity DESCRIBES a program (command, never a shell); creating it runs nothing.
//! The program is the peer's child from its spawn (its read-only `parent`): `attach` starts it, `detach` SIGKILLs it with its group; `Processes:running.members` is derived, and a write of it goes through the same two (compatibility).
//! A signal is an entity `Process:<key>:signal:<n>` and input is `Process:<key>:stdin:<n>`: created, they are delivered, and say `delivered` and `result` on themselves.
//! An interactive program (the engine's `Channel`) is a Process with its input open and the acts `stdin`, `read` and `close`: an act collects what the program said since the last collection (a cursor) and ends on `until`, quiet, a timeout or the program's exit.
//! The process reads back as status/pid/rc/output. The observed processes (`Process:<pid>@<start>`) stay read-only beside them. The bridge forwards a seat write here and publishes the props back.
use crate::observe::Node;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What a Process entity describes (its birth props), kept until it is started.
struct Spec {
    command: Vec<String>,
    cwd: String,
    timeout_s: Option<f64>,
    stdin_text: Option<String>,
    stdin_from: Option<J>,
    stdout_to: Option<String>,
    env_from: Vec<(String, String)>,
}

/// An act on a process (a signal, a line of input): an entity of its own with the outcome on itself.
struct Act {
    kind: &'static str,
    n: String,
    props: Vec<(String, J)>,
}

/// The engine's quiet window of a collection: how long the program must say nothing for a collection with no `until` to end (cliffvm's `DEFAULT_QUIET_MS`; timing of the exchange, not a limit).
const QUIET_MS: u64 = 400;
/// The engine's grace of a close: how long the program has to end after its input is closed, and again after SIGTERM (cliffvm's `CLOSE_GRACE_MS`).
const GRACE_MS: u64 = 500;
/// How long after a program's exit its last output is waited for before a collection says `exited` (cliffvm waited 30 ms for its readers).
const EXIT_SETTLE_MS: u64 = 30;

/// A collection waiting on a Process: the act it fills in (an index into the Process's acts), and what ends it.
struct Collect {
    act: usize,
    until: Option<String>,
    quiet: Duration,
    timeout: Option<Duration>,
    /// the instant it became the one being served (collections of one Process run one at a time, in order)
    t0: Option<Instant>,
    /// a close: (the grace, the phase: 0 waiting for the program to end by itself, 1 after SIGTERM, 2 after SIGKILL, when the phase began, whether a signal was needed)
    close: Option<(Duration, u8, Instant, bool)>,
}

pub struct Job {
    spec: Spec,
    child: Option<Child>,
    pid: Option<i32>,
    stdin: Option<ChildStdin>,
    out: Arc<Mutex<Vec<u8>>>,
    err: Arc<Mutex<Vec<u8>>>,
    secrets: Vec<String>,
    /// created (described, not started: only inside a write), running, exited, stopped, timeout
    status: String,
    timed_out: bool,
    stopped: bool,
    rc: Option<i64>,
    started: Option<f64>,
    finished: Option<f64>,
    deadline: Option<Instant>,
    acts: Vec<Act>,
    /// when the output last grew (the quiet of a collection is measured from it)
    last: Arc<Mutex<Instant>>,
    /// how much of the output and of the errors the collections have taken
    cursor: (usize, usize),
    exited_at: Option<Instant>,
    collects: VecDeque<Collect>,
}

impl Job {
    fn running(&self) -> bool { self.child.is_some() }
}

/// The managed processes. Every limit is the owner's opt-in (the builders below): a `Jobs::new()` has none.
pub struct Jobs {
    map: BTreeMap<String, Job>,
    /// the most running processes
    cap: Option<usize>,
    /// the most bytes of one process's stdout (and of its stderr) published
    out_cap: Option<usize>,
    /// how long a process may run, when its own `timeout_s` says nothing
    run_timeout_s: Option<f64>,
    /// How long a finished job (and its Process entity) is kept for reading; None (or 0) keeps it for ever.
    keep_finished_s: Option<f64>,
    /// The `pid@start` keys the host's observer sees now (set by the bridge each turn): members of `Processes:running` that this peer did not start.
    observed: std::collections::HashSet<String>,
}

fn drain(mut src: impl std::io::Read + Send + 'static, sink: Arc<Mutex<Vec<u8>>>, last: Arc<Mutex<Instant>>) {
    let _ = std::thread::Builder::new().name("graphlink-os-proc".into()).spawn(move || {
        let mut b = [0u8; 8192];
        loop { match src.read(&mut b) { Ok(0) | Err(_) => break, Ok(n) => { sink.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&b[..n]); *last.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now(); } } }
    });
}

/// `~/` and `~` in a command word or a path: the user's home (a command is still literal: no globs, variables or pipes).
/// A key as the observer makes them: `<pid>@<start>`.
fn is_observed_key(k: &str) -> bool { k.split_once('@').map_or(false, |(a, b)| !a.is_empty() && !b.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit())) }

fn expand_home(s: &str) -> String {
    if let Ok(home) = std::env::var("HOME") {
        if let Some(rest) = s.strip_prefix("~/") { return format!("{home}/{rest}"); }
        if s == "~" { return home; }
    }
    s.to_string()
}

fn cut_middle(s: &str, cap: Option<usize>) -> String {
    let Some(cap) = cap else { return s.to_string() };
    if s.len() <= cap { return s.to_string(); }
    let note = |n: usize| format!("\n[... {n} bytes cut ...]\n");
    let room = cap.saturating_sub(note(s.len()).len());
    let mut head = room / 2;
    while head > 0 && !s.is_char_boundary(head) { head -= 1; }
    let mut tail_from = s.len() - (room - room / 2);
    while tail_from < s.len() && !s.is_char_boundary(tail_from) { tail_from += 1; }
    format!("{}{}{}", &s[..head], note(tail_from - head), &s[tail_from..])
}

impl Jobs {
    pub fn new() -> Jobs { Jobs { map: BTreeMap::new(), cap: None, out_cap: None, run_timeout_s: None, keep_finished_s: None, observed: Default::default() } }

    /// The most running processes (an attach over it is refused).
    pub fn max_jobs(mut self, n: usize) -> Jobs { self.cap = Some(n); self }
    /// The most bytes of one process's stdout (and of its stderr) published; a longer output is cut in the middle and says so.
    pub fn out_cap(mut self, bytes: usize) -> Jobs { self.out_cap = Some(bytes); self }
    /// How long a process may run before its group is SIGKILLed (a Process's own `timeout_s` wins).
    pub fn run_timeout_s(mut self, seconds: f64) -> Jobs { self.run_timeout_s = Some(seconds); self }
    /// The finished-job retention window (seconds; 0 keeps them for ever).
    pub fn keep_finished_s(mut self, seconds: f64) -> Jobs { self.keep_finished_s = Some(seconds); self }

    /// A Process entity is created: it is only described (status `created`). `None` accepted; `Some(why)` is the refusal. An entity that exists is not created again.
    pub fn create(&mut self, key: &str, props: &J) -> Option<String> {
        if self.map.contains_key(key) { return Some(format!("refused: Process {key} exists (a Process is one-shot: use a new key for the next program)")); }
        // tolerate a double-encoded object (some models send the props as a JSON string)
        let parsed = if let J::String(s) = props { serde_json::from_str::<J>(s).ok().filter(|v| v.is_object()) } else { None };
        let v = parsed.as_ref().unwrap_or(props);
        let command: Vec<String> = v.get("command").and_then(J::as_array).map(|a| a.iter().filter_map(J::as_str).map(expand_home).collect()).unwrap_or_default();
        if command.is_empty() { return Some(format!("Process {key}: needs `command` (a non-empty list of strings; there is no shell)")); }
        let env_from = v.get("env_from").and_then(J::as_object).map(|o| o.iter().filter_map(|(k, var)| var.as_str().map(|x| (k.clone(), x.to_string()))).collect()).unwrap_or_default();
        let spec = Spec {
            command,
            cwd: expand_home(v.get("cwd").and_then(J::as_str).unwrap_or(".")),
            timeout_s: v.get("timeout_s").and_then(J::as_f64).map(|t| t.max(0.05)).or(self.run_timeout_s),
            stdin_text: v.get("stdin").and_then(J::as_str).map(str::to_string),
            stdin_from: v.get("stdin_from").cloned(),
            stdout_to: v.get("stdout_to").and_then(J::as_str).map(expand_home),
            env_from,
        };
        self.map.insert(key.to_string(), Job { spec, child: None, pid: None, stdin: None, out: Default::default(), err: Default::default(), secrets: vec![], status: "created".into(), timed_out: false, stopped: false, rc: None, started: None, finished: None, deadline: None, acts: vec![], last: Arc::new(Mutex::new(Instant::now())), cursor: (0, 0), exited_at: None, collects: VecDeque::new() });
        None
    }

    pub fn exists(&self, key: &str) -> bool { self.map.contains_key(key) }

    /// A prop of a Process that is only described (not run yet) is written: it joins the spec.
    pub fn set_prop(&mut self, key: &str, prop: &str, value: &J) -> Option<String> {
        let Some(j) = self.map.get_mut(key) else { return Some(format!("refused: no Process {key}")) };
        if j.status != "created" { return Some(format!("refused: Process {key} has started: a Process is one-shot, its props are written before it runs")); }
        match prop {
            "cwd" => if let Some(s) = value.as_str() { j.spec.cwd = expand_home(s) },
            "timeout_s" => if let Some(n) = value.as_f64() { j.spec.timeout_s = Some(n.max(0.05)) },
            "stdin" => j.spec.stdin_text = value.as_str().map(str::to_string),
            "stdin_from" => j.spec.stdin_from = Some(value.clone()),
            "stdout_to" => j.spec.stdout_to = value.as_str().map(expand_home),
            "env_from" => if let Some(o) = value.as_object() { j.spec.env_from = o.iter().filter_map(|(k, v)| v.as_str().map(|x| (k.clone(), x.to_string()))).collect() },
            "command" => if let Some(a) = value.as_array() { j.spec.command = a.iter().filter_map(J::as_str).map(expand_home).collect() },
            _ => {}
        }
        None
    }

    /// The Process entity is removed from the graph. A running one stays until it leaves `Processes:running`.
    pub fn delete(&mut self, key: &str) -> Option<String> {
        match self.map.get(key) {
            Some(j) if j.running() => Some(format!("refused: Process {key} is running: signal it (or close it) first, or take it out of Processes:running")),
            Some(_) => { self.map.remove(key); None }
            None => None,
        }
    }

    /// A refused batch takes back the Process it started: killed if it runs, and forgotten.
    pub fn discard(&mut self, key: &str) { self.kill(key); self.map.remove(key); }

    /// Whether a Process may be attached now: Ok(true) it will start, Ok(false) it runs already, Err the refusal.
    fn can_attach(&self, key: &str) -> Result<bool, String> {
        match self.map.get(key) {
            None => Err(format!("refused: no Process {key}: create it before starting it")),
            Some(j) if j.running() => Ok(false),
            Some(j) if j.status != "created" => Err(format!("refused: Process {key} has finished (status {}); a Process is one-shot: create a new one", j.status)),
            Some(_) => Ok(true),
        }
    }

    /// The owner's `max_jobs`: whether `starting` more programs while `leaving` stop would pass it.
    fn over_cap(&self, leaving: usize, starting: usize) -> bool {
        let running = self.map.values().filter(|j| j.running()).count();
        self.cap.is_some_and(|cap| running - leaving + starting > cap)
    }

    /// THE attach: a described Process starts, as a child of this peer (the creating write, or its key entering `members`). A running one stays as it is. A refusal changes nothing.
    pub fn attach(&mut self, key: &str, now: f64) -> Option<String> {
        self.reap(now);
        match self.can_attach(key) {
            Err(why) => Some(why),
            Ok(false) => None,
            Ok(true) if self.over_cap(0, 1) => Some("refused: too many processes (the owner's max_jobs)".into()),
            Ok(true) => self.start(key, now).err(),
        }
    }

    /// THE detach: a running Process of this peer is stopped (SIGKILL to its group); one that is not running stays as it is.
    pub fn detach(&mut self, key: &str) { self.kill(key); }

    /// The peer's own process: the observed `pid@start` key when the observer has it, else its pid alone.
    fn own_key(&self) -> String {
        let pid = std::process::id();
        self.observed.iter().find(|k| k.split_once('@').is_some_and(|(p, _)| p == pid.to_string())).cloned().unwrap_or_else(|| pid.to_string())
    }

    /// The id a started Process names as its `parent`: this peer's own process entity.
    pub fn parent_id(&self, ns: &str) -> String { format!("{ns}::Process:{}", self.own_key()) }

    /// The members of `Processes:running` are written (the compatibility route): a created Process that enters starts, a managed one that leaves stops, through `attach` and `detach`; the host's own processes (`pid@start`) are protected: never stopped here (leaving them out of a list is accepted: a proposal, graphlink-os/README.md). All or nothing: a refusal changes nothing.
    pub fn set_members(&mut self, value: &J, now: f64) -> Option<String> {
        self.reap(now);
        let Some(list) = value.as_array() else { return Some("refused: Processes:running.members is a list of Process keys".into()) };
        let Some(want) = list.iter().map(|k| k.as_str().map(str::to_string)).collect::<Option<Vec<String>>>() else { return Some("refused: Processes:running.members is a list of Process keys".into()) };
        let mut start = vec![];
        for k in &want {
            // a process of the host: it is in the list already (nothing to start), or it has ended since the writer read the list (it is out of the list as written)
            if !self.map.contains_key(k) && (self.observed.contains(k) || is_observed_key(k)) { continue; }
            match self.can_attach(k) {
                Err(why) => return Some(why.replace("before starting it", "before attaching it to Processes:running")),
                Ok(true) => start.push(k.clone()),
                Ok(false) => {}
            }
        }
        let gone: Vec<String> = self.map.iter().filter(|(k, j)| j.running() && !want.contains(k)).map(|(k, _)| k.clone()).collect();
        if self.over_cap(gone.len(), start.len()) { return Some("refused: too many processes (the owner's max_jobs)".into()); }
        for k in gone { self.detach(&k); }
        for k in start { if let Err(why) = self.start(&k, now) { return Some(why); } }
        None
    }

    /// The observer's keys of this turn, and the pids of the programs this peer runs (they are listed by their own key, not twice).
    pub fn set_observed(&mut self, keys: impl Iterator<Item = String>) { self.observed = keys.collect(); }
    pub fn managed_pids(&self) -> Vec<i32> { self.map.values().filter(|j| j.running()).filter_map(|j| j.pid).collect() }

    /// The keys that run now: the members of `Processes:running`.
    pub fn members(&self) -> Vec<String> { self.map.iter().filter(|(_, j)| j.running()).map(|(k, _)| k.clone()).collect() }

    fn kill(&mut self, key: &str) {
        if let Some(j) = self.map.get_mut(key) { if let Some(pid) = j.pid { unsafe { libc::kill(-pid, libc::SIGKILL); } j.stopped = true; } }
    }

    fn start(&mut self, key: &str, now: f64) -> Result<(), String> {
        let j = self.map.get(key).ok_or_else(|| format!("no Process {key}"))?;
        let sp = &j.spec;
        let mut cmd = Command::new(&sp.command[0]);
        cmd.args(&sp.command[1..]).current_dir(&sp.cwd);
        // stdout: a file (the output goes there) or piped and collected
        if let Some(p) = &sp.stdout_to {
            let f = std::fs::File::create(p).map_err(|e| format!("Process {key}: stdout_to {p}: {e}"))?;
            cmd.stdout(Stdio::from(f));
        } else { cmd.stdout(Stdio::piped()); }
        cmd.stderr(Stdio::piped());
        // stdin: a text, a finished Process's output, a file, or kept open for later `stdin` entities
        let initial: Option<Vec<u8>> = if let Some(t) = &sp.stdin_text { let mut b = t.clone().into_bytes(); b.push(b'\n'); Some(b) } else { match &sp.stdin_from {
            Some(j) if j.get("process").and_then(J::as_str).is_some() => {
                let p = j["process"].as_str().unwrap();
                let src = self.map.get(p).ok_or_else(|| format!("Process {key}: stdin_from names no process {p:?}"))?;
                if src.running() { return Err(format!("Process {key}: stdin_from {p:?} is still running: wait for it (or redirect its stdout_to a file)")); }
                Some(src.out.lock().unwrap_or_else(|e| e.into_inner()).clone())
            }
            Some(j) if j.get("file").and_then(J::as_str).is_some() => {
                let p = j["file"].as_str().unwrap();
                Some(std::fs::read(p).map_err(|e| format!("Process {key}: stdin_from {p}: {e}"))?)
            }
            _ => None,
        } };
        cmd.stdin(Stdio::piped());
        // env_from: {CHILD_VAR: ENV_VAR} -- the values are read when the process starts and masked wherever they appear in the published output
        let mut secrets: Vec<String> = Vec::new();
        for (k, var) in &sp.env_from {
            match std::env::var(var) {
                Ok(v) => { if !v.is_empty() { secrets.push(v.clone()); } cmd.env(k, v); }
                Err(_) => return Err(format!("Process {key}: environment variable {var} is not set (for {k})")),
            }
        }
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().map_err(|e| format!("Process {key}: cannot start {:?}: {e}", sp.command[0]))?;
        let pid = child.id() as i32;
        let timeout_s = sp.timeout_s;
        let (out, err) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let last = Arc::new(Mutex::new(Instant::now()));
        if let Some(o) = child.stdout.take() { drain(o, out.clone(), last.clone()); }
        if let Some(e) = child.stderr.take() { drain(e, err.clone(), last.clone()); }
        let mut stdin = child.stdin.take();
        if let Some(bytes) = initial {
            if let Some(s) = stdin.as_mut() { let _ = s.write_all(&bytes); }
            stdin = None;   // end of input: the program sees EOF
        }
        let j = self.map.get_mut(key).unwrap();
        j.child = Some(child); j.pid = Some(pid); j.stdin = stdin; j.out = out; j.err = err; j.secrets = secrets; j.last = last; j.cursor = (0, 0); j.exited_at = None;
        j.status = "running".into(); j.started = Some(now);
        j.deadline = timeout_s.map(|t| Instant::now() + Duration::from_secs_f64(t.min(3.0e8)));
        Ok(())
    }

    /// An act entity is created on a process (`kind` signal, stdin, read or close; `n` its name): it is delivered now and records `delivered` and `result` on itself. A stdin, a read and a close
    /// then COLLECT (the module's header): what the program said since the last collection is added to the act when the collection ends. A write of an act that exists again is ignored.
    /// `None` accepted; `Some(why)` is a refusal of the write itself (the act's own failure is on the act).
    pub fn act(&mut self, key: &str, kind: &'static str, n: &str, props: &J, now: f64) -> Option<String> {
        self.reap(now);
        let Some(j) = self.map.get_mut(key) else { return Some(format!("refused: no Process {key} to act on")) };
        if n.is_empty() { return Some("refused: an act needs a name after the kind".into()); }
        if j.acts.iter().any(|a| a.kind == kind && a.n == n) { return None; }
        let v = props.get("props").unwrap_or(props);
        let num = |k: &str| -> Result<Option<f64>, String> { match v.get(k) { None | Some(J::Null) => Ok(None), Some(x) => x.as_f64().filter(|t| *t >= 0.0).map(Some).ok_or_else(|| format!("refused: `{k}` is a number of {} (0 or more)", if k.ends_with("_ms") { "milliseconds" } else { "seconds" })) } };
        let (mut p, outcome): (Vec<(String, J)>, Result<(), String>) = match kind {
            "signal" => {
                let Some(signo) = v.get("signo").and_then(J::as_i64) else { return Some("refused: a signal needs `signo` (its number)".into()) };
                let r = match (j.running(), j.pid) {
                    (true, Some(pid)) => if unsafe { libc::kill(-pid, signo as i32) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().to_string()) },
                    _ => Err(format!("Process {key} is not running")),
                };
                (vec![("signo".into(), json!(signo))], r)
            }
            "stdin" => {
                let Some(text) = v.get("text").and_then(J::as_str) else { return Some("refused: input needs `text`".into()) };
                let raw = v.get("raw").and_then(J::as_bool).unwrap_or(false);
                let r = match j.stdin.as_mut() {
                    Some(s) if j.child.is_some() => s.write_all(text.as_bytes()).and_then(|_| if raw { Ok(()) } else { s.write_all(b"\n") }).and_then(|_| s.flush()).map_err(|e| e.to_string()),
                    _ if j.child.is_none() => Err(format!("Process {key} is not running")),
                    _ => Err("its input is closed (create the Process without `stdin` to keep it open)".into()),
                };
                (vec![("text".into(), json!(text))], r)
            }
            "read" => (vec![], if j.running() { Ok(()) } else { Err(format!("Process {key} is not running")) }),
            _ => {   // close: the input ends now; the grace, SIGTERM and SIGKILL follow in the turns
                let r = if j.running() { Ok(()) } else { Err(format!("Process {key} is not running")) };
                if r.is_ok() { j.stdin = None; }
                (vec![], r)
            }
        };
        let (until, quiet, timeout, grace) = (v.get("until").and_then(J::as_str).filter(|u| !u.is_empty()).map(String::from), num("quiet_ms"), num("timeout_s"), num("grace_ms"));
        for x in [&quiet, &timeout, &grace] { if let Err(why) = x { return Some(why.clone()); } }
        if kind == "stdin" { if let Some(r) = v.get("raw") { p.push(("raw".into(), r.clone())); } }
        p.push(("delivered".into(), json!(outcome.is_ok())));
        p.push(("result".into(), json!(match &outcome { Ok(()) => "delivered".to_string(), Err(e) => format!("not delivered: {e}") })));
        j.acts.push(Act { kind, n: n.to_string(), props: p });
        if outcome.is_ok() && kind != "signal" {
            let ms = |x: Result<Option<f64>, String>, d: u64| Duration::from_secs_f64(x.ok().flatten().map(|m| m / 1000.0).unwrap_or(d as f64 / 1000.0));
            j.collects.push_back(Collect {
                act: j.acts.len() - 1, until, quiet: ms(quiet, QUIET_MS), t0: None,
                timeout: timeout.ok().flatten().map(Duration::from_secs_f64),
                close: if kind == "close" { Some((ms(grace, GRACE_MS), 0, Instant::now(), false)) } else { None },
            });
        }
        None
    }

    /// Whether the act `kind` `n` of the Process `key` is made.
    pub fn has_act(&self, key: &str, kind: &str, n: &str) -> bool { self.map.get(key).is_some_and(|j| j.acts.iter().any(|a| a.kind == kind && a.n == n)) }

    /// An act written prop by prop that cannot be made (the seat's door cannot be answered with a refusal any more): the act exists, not delivered, with the reason. False when there is no such Process.
    pub fn fail_act(&mut self, key: &str, kind: &'static str, n: &str, why: &str) -> bool {
        let Some(j) = self.map.get_mut(key) else { return false };
        let why = why.strip_prefix("refused: ").unwrap_or(why);
        j.acts.push(Act { kind, n: n.to_string(), props: vec![("delivered".into(), json!(false)), ("result".into(), json!(format!("not delivered: {why}")))] });
        true
    }

    /// Serve the collections of one Process: the first waiting one, until it ends; then the next.
    fn collect(j: &mut Job) {
        while let Some(c) = j.collects.front_mut() {
            let now = Instant::now();
            let t0 = *c.t0.get_or_insert(now);
            let (out, err) = (j.out.lock().unwrap_or_else(|e| e.into_inner()).clone(), j.err.lock().unwrap_or_else(|e| e.into_inner()).clone());
            let text = |b: &[u8], from: usize| -> String { j.secrets.iter().fold(String::from_utf8_lossy(&b[from.min(b.len())..]).into_owned(), |t, s| t.replace(s.as_str(), "***")) };
            let (so, se) = (text(&out, j.cursor.0), text(&err, j.cursor.1));
            let exited = j.child.is_none() && j.exited_at.is_some_and(|t| now.duration_since(t) >= Duration::from_millis(EXIT_SETTLE_MS));
            let mut extra: Vec<(String, J)> = vec![];
            if let Some((grace, phase, since, killed)) = c.close.as_mut() {
                if !exited {
                    if now.duration_since(*since) >= *grace {
                        match *phase {
                            0 => { if let Some(pid) = j.pid { unsafe { libc::kill(-pid, libc::SIGTERM); } } *killed = true; *phase = 1; *since = now; }
                            1 => { if let Some(pid) = j.pid { unsafe { libc::kill(-pid, libc::SIGKILL); } } *phase = 2; *since = now; }
                            _ => {}
                        }
                    }
                    return;
                }
                extra.push(("killed".into(), json!(*killed)));
                extra.push(("exit_rc".into(), json!(j.rc)));
            } else {
                let matched = c.until.as_ref().is_some_and(|u| so.contains(u.as_str()) || se.contains(u.as_str()));
                let timed_out = c.timeout.is_some_and(|t| now.duration_since(t0) >= t);
                let quiet_done = c.until.is_none() && now >= (*j.last.lock().unwrap_or_else(|e| e.into_inner())).max(t0) + c.quiet;
                if !(matched || exited || timed_out || quiet_done) { return; }
                extra.push(("matched".into(), json!(matched)));
                extra.push(("status".into(), json!(if exited { "exited" } else if matched { "ok" } else if timed_out { "timeout" } else { "ok" })));
                if exited { extra.push(("rc".into(), json!(j.rc))); }
            }
            extra.push(("stdout".into(), json!(so)));
            extra.push(("stderr".into(), json!(se)));
            extra.push(("stdout_bytes".into(), json!(out.len() - j.cursor.0.min(out.len()))));
            extra.push(("stderr_bytes".into(), json!(err.len() - j.cursor.1.min(err.len()))));
            extra.push(("ms".into(), json!(now.duration_since(t0).as_millis() as u64)));
            extra.push(("collected".into(), json!(true)));
            j.cursor = (out.len(), err.len());
            let act = c.act;
            j.collects.pop_front();
            j.acts[act].props.extend(extra);
        }
    }

    /// One turn: reap the children that ended and kill the ones past their timeout. `now` is epoch seconds (the props' clock).
    pub fn reap(&mut self, now: f64) {
        for j in self.map.values_mut() {
            let waited = j.child.as_mut().map(|c| c.try_wait());
            match waited {
                Some(Ok(Some(st))) => {
                    j.rc = st.code().map(|c| c as i64);
                    j.status = if j.timed_out { "timeout".into() } else if j.stopped { "stopped".into() } else { "exited".into() };
                    if j.timed_out && j.rc.is_none() { j.rc = Some(124); }
                    j.finished = Some(now);
                    j.child = None;
                    j.stdin = None;
                    j.exited_at = Some(Instant::now());
                }
                Some(Ok(None)) => {
                    if !j.timed_out && j.deadline.map(|d| Instant::now() >= d).unwrap_or(false) {
                        if let Some(pid) = j.pid { unsafe { libc::kill(-pid, libc::SIGKILL); } }
                        j.timed_out = true;
                        j.status = "timeout".into();
                        j.rc = Some(124);
                        j.finished = Some(now);
                    }
                }
                _ => {}
            }
        }
        for j in self.map.values_mut() { Jobs::collect(j); }
        if let Some(keep) = self.keep_finished_s.filter(|k| *k > 0.0) {
            let gone: Vec<String> = self.map.iter().filter(|(_, j)| j.finished.map(|t| now - t >= keep).unwrap_or(false) && j.collects.is_empty()).map(|(k, _)| k.clone()).collect();
            for k in gone { self.map.remove(&k); }
        }
    }

    /// The nodes this turn: `Processes:running` (its members), one Process per job with its state, and one entity per act.
    pub fn nodes(&self, ns: &str, now: f64) -> Vec<Node> {
        let mut out = vec![Node::new(format!("{ns}::Processes:running")).set("members", J::Array(self.members().into_iter().map(J::String).collect())).meta("os:process", now)];
        for (key, j) in &self.map {
            let mask = |s: String| -> String { j.secrets.iter().fold(s, |s, k| s.replace(k.as_str(), "***")) };   // every secret handed over, however short
            let out_s = mask(String::from_utf8_lossy(&j.out.lock().unwrap_or_else(|e| e.into_inner())).into_owned());
            let err_s = mask(String::from_utf8_lossy(&j.err.lock().unwrap_or_else(|e| e.into_inner())).into_owned());
            let mut n = Node::new(format!("{ns}::Process:{key}"))
                .set("command", J::Array(j.spec.command.iter().map(|a| json!(a)).collect()))
                .set("cwd", j.spec.cwd.clone())
                .set("status", j.status.clone())
                .set("running", j.running())
                .set("parent", if j.status != "created" { self.parent_id(ns) } else { String::new() });
            if let Some(t) = j.started { n = n.set("started", t); }
            // what a program has not produced yet is not published: the seat reads it as pending (the names are listed by `meta_node`), and `wait_s` says how long it may take
            if j.running() { if let Some(t) = j.spec.timeout_s { n = n.set("wait_s", t); } } else if j.status != "created" {
                n = n.set("finished", j.finished)
                    .set("output", cut_middle(&out_s, self.out_cap))
                    .set("errors", cut_middle(&err_s, self.out_cap))
                    .set("output_bytes", out_s.len() as u64)
                    .set("errors_bytes", err_s.len() as u64);
                if let Some(c) = j.rc { n = n.set("rc", c); }
            }
            if let Some(p) = j.pid { n = n.set("pid", p); }
            if let Some(p) = &j.spec.stdout_to { n = n.set("stdout_to", p.clone()); }
            out.push(n.meta("os:process", now));
            for a in &j.acts {
                let mut an = Node::new(format!("{ns}::Process:{key}:{}:{}", a.kind, a.n));
                for (k, v) in &a.props { an = an.set(k, v.clone()); }
                out.push(an.meta("os:process", now));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn jobs() -> Jobs { Jobs::new().max_jobs(8).out_cap(4096).run_timeout_s(30.0) }
    fn reap_all(j: &mut Jobs) { for _ in 0..50 { j.reap(1.0); std::thread::sleep(Duration::from_millis(20)); } }
    fn node(j: &Jobs, eid: &str) -> Vec<(String, J)> { j.nodes("os", 1.0).into_iter().find(|n| n.eid == eid).map(|n| n.props).unwrap_or_default() }
    fn prop(j: &Jobs, key: &str, p: &str) -> J { node(j, &format!("os::Process:{key}")).into_iter().find(|(k, _)| k == p).map(|(_, v)| v).unwrap_or(J::Null) }
    /// Describe a program and attach it to the running processes.
    fn run(j: &mut Jobs, key: &str, props: J) -> Option<String> {
        if let Some(why) = j.create(key, &props) { return Some(why); }
        j.attach(key, 1.0)
    }

    #[test]
    fn creating_a_process_runs_nothing_attaching_it_runs_it() {
        let mut j = jobs();
        assert!(j.create("e", &json!({"command":["/bin/echo","hi"]})).is_none());
        assert_eq!(prop(&j, "e", "status"), "created");
        reap_all(&mut j);
        assert_eq!(prop(&j, "e", "status"), "created", "described, not run");
        assert!(j.set_members(&json!(["e"]), 1.0).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "e", "status"), "exited");
        assert_eq!(prop(&j, "e", "rc"), 0);
        assert_eq!(prop(&j, "e", "output"), "hi\n");
        assert_eq!(prop(&j, "e", "running"), false);
        assert_eq!(node(&j, "os::Processes:running").into_iter().find(|(k, _)| k == "members").unwrap().1, json!([]), "it left the running processes when it ended");
    }

    #[test]
    fn max_jobs_counts_running_processes_not_finished_ones() {
        let mut j = Jobs::new().max_jobs(1).out_cap(4096).run_timeout_s(30.0);
        assert!(run(&mut j, "a", json!({"command":["/bin/echo","a"]})).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "a", "status"), "exited");
        assert!(run(&mut j, "b", json!({"command":["/bin/echo","b"]})).is_none(), "a finished job must not hold the only job slot");
        reap_all(&mut j);
        assert_eq!(prop(&j, "b", "status"), "exited");
        assert!(run(&mut j, "c", json!({"command":["/bin/sleep","30"]})).is_none());
        assert!(run(&mut j, "d", json!({"command":["/bin/sleep","30"]})).expect("over the cap").contains("max_jobs"));
        assert_eq!(prop(&j, "d", "status"), "created", "a refused attach changes nothing");
        assert!(j.set_members(&json!([]), 1.0).is_none());
    }

    #[test]
    fn stdin_text_and_a_process_pipe_are_fed_then_closed() {
        let mut j = jobs();
        assert!(run(&mut j, "a", json!({"command":["/bin/echo","piped"]})).is_none());
        reap_all(&mut j);
        assert!(run(&mut j, "b", json!({"command":["/bin/cat"],"stdin_from":{"process":"a"}})).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "b", "output"), "piped\n");
        assert!(run(&mut j, "c", json!({"command":["/bin/cat"],"stdin":"given"})).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "c", "output"), "given\n");
    }

    #[test]
    fn timeout_kills_the_group_and_leaving_the_running_processes_stops_it() {
        let mut j = jobs();
        assert!(run(&mut j, "t", json!({"command":["/bin/sleep","30"],"timeout_s":0.05})).is_none());
        std::thread::sleep(Duration::from_millis(250));
        j.reap(2.0);
        assert_eq!(prop(&j, "t", "status"), "timeout");
        assert!(run(&mut j, "s", json!({"command":["/bin/sleep","30"]})).is_none());
        assert!(j.set_members(&json!([]), 1.0).is_none(), "detached: stopped");
        std::thread::sleep(Duration::from_millis(100));
        j.reap(2.0);
        assert_eq!(prop(&j, "s", "status"), "stopped");
        assert!(prop(&j, "s", "finished") != J::Null, "the entity stays readable");
    }

    #[test]
    fn a_signal_and_an_input_are_entities_that_say_what_happened_to_them() {
        let mut j = jobs();
        assert!(run(&mut j, "c", json!({"command":["/bin/cat"]})).is_none());
        assert!(j.act("c", "stdin", "1", &json!({"props":{"text":"fed"}}), 1.0).is_none());
        let a = node(&j, "os::Process:c:stdin:1");
        assert!(a.contains(&("delivered".into(), json!(true))) && a.contains(&("result".into(), json!("delivered"))), "{a:?}");
        std::thread::sleep(Duration::from_millis(100));
        assert!(j.act("c", "signal", "1", &json!({"props":{"signo":15}}), 1.0).is_none());
        assert!(node(&j, "os::Process:c:signal:1").contains(&("delivered".into(), json!(true))));
        reap_all(&mut j);
        assert_eq!(prop(&j, "c", "output"), "fed\n");
        assert!(j.act("c", "signal", "2", &json!({"props":{"signo":15}}), 2.0).is_none(), "an act on a finished process is recorded, not delivered");
        let late = node(&j, "os::Process:c:signal:2");
        assert!(late.contains(&("delivered".into(), json!(false))), "{late:?}");
        assert!(late.iter().any(|(k, v)| k == "result" && v.as_str().unwrap_or("").contains("not running")));
        assert!(j.act("nope", "signal", "1", &json!({"props":{"signo":15}}), 2.0).is_some(), "no process, no act");
    }

    #[test]
    fn command_is_required_and_a_finished_process_is_one_shot() {
        let mut j = jobs();
        assert!(j.create("x", &json!({"cmd":"echo hi"})).is_some(), "a string cmd is refused: no shell");
        assert!(j.create("x", &json!({"command":[]})).is_some());
        assert!(j.set_members(&json!(["x"]), 1.0).expect("nothing to attach").contains("no Process"));
        assert!(run(&mut j, "e", json!({"command":["/bin/echo","first"]})).is_none());
        reap_all(&mut j);
        let why = j.set_members(&json!(["e"]), 2.0).expect("a finished Process cannot be attached again");
        assert!(why.contains("one-shot"), "{why}");
        assert!(j.create("e", &json!({"command":["/bin/echo","second"]})).is_some(), "the key is taken");
        assert_eq!(prop(&j, "e", "output"), "first\n", "the first result is not overwritten");
        assert!(j.delete("e").is_none(), "a finished Process can be removed");
        assert!(run(&mut j, "e", json!({"command":["/bin/echo","third"]})).is_none(), "the removed key is new again");
        reap_all(&mut j);
        assert_eq!(prop(&j, "e", "output"), "third\n");
    }

    #[test]
    fn a_running_process_is_removed_from_the_running_ones_first() {
        let mut j = jobs();
        assert!(run(&mut j, "r", json!({"command":["/bin/sleep","30"]})).is_none());
        assert!(j.delete("r").expect("running").contains("Processes:running"));
        assert!(j.set_members(&json!([]), 1.0).is_none());
    }

    #[test]
    fn a_running_program_withholds_what_it_has_not_produced_and_says_how_long_it_may_take() {
        let mut j = jobs();
        assert!(run(&mut j, "w", json!({"command":["/bin/sleep","0.4"],"timeout_s":40.0})).is_none());
        let names = |j: &Jobs| -> Vec<String> { j.nodes("os", 1.0).into_iter().find(|n| n.eid == "os::Process:w").unwrap().props.into_iter().map(|(k, _)| k).collect() };
        for n in ["output", "errors", "rc", "finished", "output_bytes", "errors_bytes"] { assert!(!names(&j).contains(&n.to_string()), "{n} is not there while it runs"); }
        assert_eq!(prop(&j, "w", "status"), "running");
        assert_eq!(prop(&j, "w", "wait_s"), 40.0, "the owner says how long its answer may take");
        for _ in 0..100 { j.reap(1.0); if prop(&j, "w", "status") != "running" { break; } std::thread::sleep(Duration::from_millis(20)); }
        for n in ["output", "errors", "rc", "finished"] { assert!(names(&j).contains(&n.to_string()), "{n} is there once it has ended"); }
        assert!(!names(&j).contains(&"wait_s".to_string()), "nothing is awaited any more");
    }

    #[test]
    fn a_finished_process_is_garbage_collected_after_the_keep_window() {
        let mut j = jobs().keep_finished_s(0.01);
        assert!(run(&mut j, "e", json!({"command":["/bin/echo","gone"]})).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "e", "status"), "exited");
        std::thread::sleep(Duration::from_millis(30));
        j.reap(2.0);
        assert_eq!(prop(&j, "e", "status"), J::Null, "the finished entity is retired after the window");
    }

    #[test]
    fn stdout_can_go_to_a_file() {
        let d = std::env::temp_dir().join(format!("proc-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("o.txt");
        let mut j = jobs();
        assert!(run(&mut j, "f", json!({"command":["/bin/echo","to-file"],"stdout_to":f.to_str().unwrap()})).is_none());
        reap_all(&mut j);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "to-file\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// reap until `done` holds (the collections are driven by the turns)
    fn until(j: &mut Jobs, what: &str, done: impl Fn(&Jobs) -> bool) {
        for _ in 0..300 { j.reap(1.0); if done(j) { return; } std::thread::sleep(Duration::from_millis(10)); }
        panic!("{what} never happened");
    }
    fn act_prop(j: &Jobs, eid: &str, p: &str) -> J { node(j, eid).into_iter().find(|(k, _)| k == p).map(|(_, v)| v).unwrap_or(J::Null) }

    #[test]
    fn nothing_is_limited_unless_the_owner_set_a_limit() {
        let mut j = Jobs::new();
        for i in 0..40 { assert!(run(&mut j, &format!("s{i}"), json!({"command":["/bin/sleep","30"]})).is_none(), "no max_jobs: {i}"); }
        assert_eq!(prop(&j, "s0", "wait_s"), J::Null, "no run timeout: nothing is awaited");
        assert!(j.set_members(&json!([]), 1.0).is_none());
        reap_all(&mut j);
        assert_eq!(run(&mut j, "big", json!({"command":["/usr/bin/head","-c","200000","/dev/zero"]})), None);
        until(&mut j, "the end", |j| prop(j, "big", "status") == "exited");
        assert_eq!(prop(&j, "big", "output").as_str().unwrap().len(), 200_000, "no out_cap: the whole output");
        assert!(run(&mut j, "k", json!({"command":["/bin/echo","kept"]})).is_none());
        until(&mut j, "the end", |j| prop(j, "k", "status") == "exited");
        j.reap(1.0e12);
        assert_eq!(prop(&j, "k", "output"), "kept\n", "no keep_finished_s: a finished Process stays for ever");
    }

    #[test]
    fn a_secret_handed_to_a_program_is_masked_however_short() {
        std::env::set_var("GL_OS_SHORT", "abc");
        let mut j = jobs();
        assert!(run(&mut j, "m", json!({"command":["/bin/sh","-c","echo $S"],"env_from":{"S":"GL_OS_SHORT"}})).is_none());
        until(&mut j, "the end", |j| prop(j, "m", "status") == "exited");
        assert_eq!(prop(&j, "m", "output"), "***\n");
    }

    #[test]
    fn a_channel_is_a_process_with_an_open_input_and_acts_that_collect_what_it_said_since_the_last_collection() {
        let mut j = jobs();
        assert!(run(&mut j, "c", json!({"command":["/bin/cat"]})).is_none());
        assert!(j.act("c", "stdin", "1", &json!({"text":"hello"}), 1.0).is_none());
        let a = "os::Process:c:stdin:1";
        until(&mut j, "the first collection", |j| act_prop(j, a, "collected") == json!(true));
        assert_eq!(act_prop(&j, a, "stdout"), "hello\n");
        assert_eq!((act_prop(&j, a, "delivered"), act_prop(&j, a, "status"), act_prop(&j, a, "matched")), (json!(true), json!("ok"), json!(false)));
        // the cursor: the second collection holds only what is new, and waits for `until`
        assert!(j.act("c", "stdin", "2", &json!({"text":"again","until":"again"}), 1.0).is_none());
        until(&mut j, "the second", |j| act_prop(j, "os::Process:c:stdin:2", "collected") == json!(true));
        assert_eq!(act_prop(&j, "os::Process:c:stdin:2", "stdout"), "again\n");
        assert_eq!(act_prop(&j, "os::Process:c:stdin:2", "matched"), json!(true));
        // raw: no newline is added
        assert!(j.act("c", "stdin", "3", &json!({"text":"raw","raw":true,"quiet_ms":50}), 1.0).is_none());
        until(&mut j, "the third", |j| act_prop(j, "os::Process:c:stdin:3", "collected") == json!(true));
        assert_eq!(act_prop(&j, "os::Process:c:stdin:3", "stdout"), "raw");
        assert_eq!(prop(&j, "c", "status"), "running", "the program keeps its own life between collections");
        assert!(j.set_members(&json!([]), 1.0).is_none());
    }

    #[test]
    fn a_read_collects_what_the_program_said_on_its_own_and_a_timeout_leaves_it_running() {
        let mut j = jobs();
        assert!(run(&mut j, "r", json!({"command":["/bin/sh","-c","sleep 0.3; echo late; sleep 30"]})).is_none());
        assert!(j.act("r", "read", "1", &json!({"until":"zzz","timeout_s":0.1}), 1.0).is_none());
        until(&mut j, "the timeout", |j| act_prop(j, "os::Process:r:read:1", "collected") == json!(true));
        assert_eq!((act_prop(&j, "os::Process:r:read:1", "status"), act_prop(&j, "os::Process:r:read:1", "stdout")), (json!("timeout"), json!("")));
        assert!(j.act("r", "read", "2", &json!({"until":"late"}), 1.0).is_none());
        until(&mut j, "the match", |j| act_prop(j, "os::Process:r:read:2", "collected") == json!(true));
        assert_eq!((act_prop(&j, "os::Process:r:read:2", "stdout"), act_prop(&j, "os::Process:r:read:2", "matched")), (json!("late\n"), json!(true)));
        assert!(j.set_members(&json!([]), 1.0).is_none());
    }

    #[test]
    fn a_collection_ends_when_the_program_exits_and_says_its_rc() {
        let mut j = jobs();
        assert!(run(&mut j, "e", json!({"command":["/bin/sh","-c","sleep 0.2; echo bye; exit 3"]})).is_none());
        assert!(j.act("e", "read", "1", &json!({"until":"never"}), 1.0).is_none());
        until(&mut j, "the exit", |j| act_prop(j, "os::Process:e:read:1", "collected") == json!(true));
        let a = "os::Process:e:read:1";
        assert_eq!((act_prop(&j, a, "status"), act_prop(&j, a, "rc"), act_prop(&j, a, "stdout")), (json!("exited"), json!(3), json!("bye\n")));
    }

    #[test]
    fn close_ends_the_input_then_term_then_kill_and_says_what_was_left() {
        let mut j = jobs();
        assert!(run(&mut j, "c", json!({"command":["/bin/cat"]})).is_none());
        assert!(j.act("c", "close", "1", &json!({"grace_ms": 2000}), 1.0).is_none());
        until(&mut j, "cat ends by itself", |j| act_prop(j, "os::Process:c:close:1", "exit_rc") != J::Null);
        assert_eq!((act_prop(&j, "os::Process:c:close:1", "killed"), act_prop(&j, "os::Process:c:close:1", "exit_rc")), (json!(false), json!(0)));
        assert!(run(&mut j, "s", json!({"command":["/bin/sleep","30"]})).is_none());
        assert!(j.act("s", "close", "1", &json!({"grace_ms": 50}), 1.0).is_none());
        until(&mut j, "sleep is terminated", |j| act_prop(j, "os::Process:s:close:1", "killed") != J::Null);
        assert_eq!(act_prop(&j, "os::Process:s:close:1", "killed"), json!(true));
        assert!(j.act("s", "stdin", "9", &json!({"text":"x"}), 2.0).is_none());
        assert_eq!(act_prop(&j, "os::Process:s:stdin:9", "delivered"), json!(false), "a closed channel takes no input");
    }
}
