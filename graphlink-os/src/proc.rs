//! The Process component: the OS peer's graph of programs (docs/entity-api.md). A `Process:<key>` entity DESCRIBES a program (argv, never a shell); creating it runs nothing.
//! The program runs while it is a member of the collection `Processes:running` (the peer's reconcile: a key that enters `members` starts, one that leaves is SIGKILLed with its group).
//! A signal is an entity `Process:<key>:signal:<n>` and input is `Process:<key>:stdin:<n>`: created, they are delivered, and say `delivered` and `result` on themselves.
//! The process reads back as status/pid/rc/output. The observed processes (`Process:<pid>@<start>`) stay read-only beside them. The bridge forwards a seat write here and publishes the props back.
use crate::observe::Node;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What a Process entity describes (its birth props), kept until it is started.
struct Spec {
    argv: Vec<String>,
    cwd: String,
    timeout_s: f64,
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

pub struct Job {
    spec: Spec,
    child: Option<Child>,
    pid: Option<i32>,
    stdin: Option<ChildStdin>,
    out: Arc<Mutex<Vec<u8>>>,
    err: Arc<Mutex<Vec<u8>>>,
    secrets: Vec<String>,
    /// created (described, not attached), running, exited, stopped, timeout
    status: String,
    timed_out: bool,
    stopped: bool,
    rc: Option<i64>,
    started: Option<f64>,
    finished: Option<f64>,
    deadline: Option<Instant>,
    acts: Vec<Act>,
}

impl Job {
    fn running(&self) -> bool { self.child.is_some() }
}

pub struct Jobs {
    map: BTreeMap<String, Job>,
    cap: usize,
    out_cap: usize,
    run_timeout_s: f64,
    /// How long a finished job (and its Process entity) is kept for reading. 0 keeps it for ever.
    keep_finished_s: f64,
}

fn drain(mut src: impl std::io::Read + Send + 'static, sink: Arc<Mutex<Vec<u8>>>) {
    let _ = std::thread::Builder::new().name("graphlink-os-proc".into()).spawn(move || {
        let mut b = [0u8; 8192];
        loop { match src.read(&mut b) { Ok(0) | Err(_) => break, Ok(n) => { sink.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&b[..n]); } } }
    });
}

/// `~/` and `~` in an argv word or a path: the user's home (argv is still literal: no globs, variables or pipes).
fn expand_home(s: &str) -> String {
    if let Ok(home) = std::env::var("HOME") {
        if let Some(rest) = s.strip_prefix("~/") { return format!("{home}/{rest}"); }
        if s == "~" { return home; }
    }
    s.to_string()
}

fn cut_middle(s: &str, cap: usize) -> String {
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
    pub fn new(cap: usize, out_cap: usize, run_timeout_s: f64) -> Jobs { Jobs { map: BTreeMap::new(), cap, out_cap, run_timeout_s, keep_finished_s: 600.0 } }

    /// Change the finished-job retention window (seconds; 0 keeps them for ever).
    pub fn keep_finished_s(mut self, seconds: f64) -> Jobs { self.keep_finished_s = seconds; self }

    /// A Process entity is created: it is only described (status `created`). `None` accepted; `Some(why)` is the refusal. An entity that exists is not created again.
    pub fn create(&mut self, key: &str, props: &J) -> Option<String> {
        if self.map.contains_key(key) { return Some(format!("refused: Process {key} exists (a Process is one-shot: use a new key for the next program)")); }
        // tolerate a double-encoded object (some models send the props as a JSON string)
        let parsed = if let J::String(s) = props { serde_json::from_str::<J>(s).ok().filter(|v| v.is_object()) } else { None };
        let v = parsed.as_ref().unwrap_or(props);
        let argv: Vec<String> = v.get("argv").and_then(J::as_array).map(|a| a.iter().filter_map(J::as_str).map(expand_home).collect()).unwrap_or_default();
        if argv.is_empty() { return Some(format!("Process {key}: needs `argv` (a non-empty list of strings; there is no shell)")); }
        let env_from = v.get("env_from").and_then(J::as_object).map(|o| o.iter().filter_map(|(k, var)| var.as_str().map(|x| (k.clone(), x.to_string()))).collect()).unwrap_or_default();
        let spec = Spec {
            argv,
            cwd: expand_home(v.get("cwd").and_then(J::as_str).unwrap_or(".")),
            timeout_s: v.get("timeout_s").and_then(J::as_f64).unwrap_or(self.run_timeout_s).max(0.05),
            stdin_text: v.get("stdin").and_then(J::as_str).map(str::to_string),
            stdin_from: v.get("stdin_from").cloned(),
            stdout_to: v.get("stdout_to").and_then(J::as_str).map(expand_home),
            env_from,
        };
        self.map.insert(key.to_string(), Job { spec, child: None, pid: None, stdin: None, out: Default::default(), err: Default::default(), secrets: vec![], status: "created".into(), timed_out: false, stopped: false, rc: None, started: None, finished: None, deadline: None, acts: vec![] });
        None
    }

    pub fn exists(&self, key: &str) -> bool { self.map.contains_key(key) }

    /// A prop of a Process that is only described (not run yet) is written: it joins the spec.
    pub fn set_prop(&mut self, key: &str, prop: &str, value: &J) -> Option<String> {
        let Some(j) = self.map.get_mut(key) else { return Some(format!("refused: no Process {key}")) };
        if j.status != "created" { return Some(format!("refused: Process {key} has started: a Process is one-shot, its props are written before it runs")); }
        match prop {
            "cwd" => if let Some(s) = value.as_str() { j.spec.cwd = expand_home(s) },
            "timeout_s" => if let Some(n) = value.as_f64() { j.spec.timeout_s = n.max(0.05) },
            "stdin" => j.spec.stdin_text = value.as_str().map(str::to_string),
            "stdin_from" => j.spec.stdin_from = Some(value.clone()),
            "stdout_to" => j.spec.stdout_to = value.as_str().map(expand_home),
            "env_from" => if let Some(o) = value.as_object() { j.spec.env_from = o.iter().filter_map(|(k, v)| v.as_str().map(|x| (k.clone(), x.to_string()))).collect() },
            "argv" => if let Some(a) = value.as_array() { j.spec.argv = a.iter().filter_map(J::as_str).map(expand_home).collect() },
            _ => {}
        }
        None
    }

    /// The Process entity is removed from the graph. A running one stays until it leaves `Processes:running`.
    pub fn delete(&mut self, key: &str) -> Option<String> {
        match self.map.get(key) {
            Some(j) if j.running() => Some(format!("refused: Process {key} is running: remove it from Processes:running first")),
            Some(_) => { self.map.remove(key); None }
            None => None,
        }
    }

    /// The members of `Processes:running` are written: what enters runs, what leaves is killed. All or nothing: a refusal changes nothing.
    pub fn set_members(&mut self, value: &J, now: f64) -> Option<String> {
        self.reap(now);
        let Some(list) = value.as_array() else { return Some("refused: Processes:running.members is a list of Process keys".into()) };
        let Some(want) = list.iter().map(|k| k.as_str().map(str::to_string)).collect::<Option<Vec<String>>>() else { return Some("refused: Processes:running.members is a list of Process keys".into()) };
        let mut start = vec![];
        for k in &want {
            match self.map.get(k) {
                None => return Some(format!("refused: no Process {k}: create it before attaching it to Processes:running")),
                Some(j) if j.running() => {}
                Some(j) if j.status != "created" => return Some(format!("refused: Process {k} has finished (status {}); a Process is one-shot: create a new one", j.status)),
                Some(_) => start.push(k.clone()),
            }
        }
        let running = self.map.values().filter(|j| j.running()).count();
        let leaving = self.map.iter().filter(|(k, j)| j.running() && !want.contains(k)).count();
        if running - leaving + start.len() > self.cap { return Some("refused: too many processes (the owner's max_jobs)".into()); }
        let gone: Vec<String> = self.map.iter().filter(|(k, j)| j.running() && !want.contains(k)).map(|(k, _)| k.clone()).collect();
        for k in gone { self.kill(&k); }
        for k in start { if let Err(why) = self.start(&k, now) { return Some(why); } }
        None
    }

    /// The keys that run now: the members of `Processes:running`.
    pub fn members(&self) -> Vec<String> { self.map.iter().filter(|(_, j)| j.running()).map(|(k, _)| k.clone()).collect() }

    fn kill(&mut self, key: &str) {
        if let Some(j) = self.map.get_mut(key) { if let Some(pid) = j.pid { unsafe { libc::kill(-pid, libc::SIGKILL); } j.stopped = true; } }
    }

    fn start(&mut self, key: &str, now: f64) -> Result<(), String> {
        let j = self.map.get(key).ok_or_else(|| format!("no Process {key}"))?;
        let sp = &j.spec;
        let mut cmd = Command::new(&sp.argv[0]);
        cmd.args(&sp.argv[1..]).current_dir(&sp.cwd);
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
                Ok(v) => { if v.chars().count() >= 16 { secrets.push(v.clone()); } cmd.env(k, v); }
                Err(_) => return Err(format!("Process {key}: environment variable {var} is not set (for {k})")),
            }
        }
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().map_err(|e| format!("Process {key}: cannot start {:?}: {e}", sp.argv[0]))?;
        let pid = child.id() as i32;
        let timeout_s = sp.timeout_s;
        let (out, err) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        if let Some(o) = child.stdout.take() { drain(o, out.clone()); }
        if let Some(e) = child.stderr.take() { drain(e, err.clone()); }
        let mut stdin = child.stdin.take();
        if let Some(bytes) = initial {
            if let Some(s) = stdin.as_mut() { let _ = s.write_all(&bytes); }
            stdin = None;   // end of input: the program sees EOF
        }
        let j = self.map.get_mut(key).unwrap();
        j.child = Some(child); j.pid = Some(pid); j.stdin = stdin; j.out = out; j.err = err; j.secrets = secrets;
        j.status = "running".into(); j.started = Some(now);
        j.deadline = Some(Instant::now() + Duration::from_secs_f64(timeout_s));
        Ok(())
    }

    /// An act entity is created on a process (`kind` signal or stdin, `n` its name): it is delivered now and records `delivered` and `result` on itself. A write of an act that
    /// exists again is ignored. `None` accepted; `Some(why)` is a refusal of the write itself (the act's own failure is on the act).
    pub fn act(&mut self, key: &str, kind: &'static str, n: &str, props: &J, now: f64) -> Option<String> {
        self.reap(now);
        let Some(j) = self.map.get_mut(key) else { return Some(format!("refused: no Process {key} to act on")) };
        if n.is_empty() { return Some("refused: an act needs a name after the kind".into()); }
        if j.acts.iter().any(|a| a.kind == kind && a.n == n) { return None; }
        let v = props.get("props").unwrap_or(props);
        let (mut p, outcome): (Vec<(String, J)>, Result<(), String>) = if kind == "signal" {
            let Some(signo) = v.get("signo").and_then(J::as_i64) else { return Some("refused: a signal needs `signo` (its number)".into()) };
            let r = match (j.running(), j.pid) {
                (true, Some(pid)) => if unsafe { libc::kill(-pid, signo as i32) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().to_string()) },
                _ => Err(format!("Process {key} is not running")),
            };
            (vec![("signo".into(), json!(signo))], r)
        } else {
            let Some(text) = v.get("text").and_then(J::as_str) else { return Some("refused: input needs `text`".into()) };
            let r = match j.stdin.as_mut() {
                Some(s) if j.child.is_some() => s.write_all(text.as_bytes()).and_then(|_| s.write_all(b"\n")).and_then(|_| s.flush()).map_err(|e| e.to_string()),
                _ if j.child.is_none() => Err(format!("Process {key} is not running")),
                _ => Err("its input is closed (create the Process without `stdin` to keep it open)".into()),
            };
            (vec![("text".into(), json!(text))], r)
        };
        p.push(("delivered".into(), json!(outcome.is_ok())));
        p.push(("result".into(), json!(match outcome { Ok(()) => "delivered".to_string(), Err(e) => format!("not delivered: {e}") })));
        j.acts.push(Act { kind, n: n.to_string(), props: p });
        None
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
        if self.keep_finished_s > 0.0 {
            let gone: Vec<String> = self.map.iter().filter(|(_, j)| j.finished.map(|t| now - t >= self.keep_finished_s).unwrap_or(false)).map(|(k, _)| k.clone()).collect();
            for k in gone { self.map.remove(&k); }
        }
    }

    /// The nodes this turn: `Processes:running` (its members), one Process per job with its state, and one entity per act.
    pub fn nodes(&self, ns: &str, now: f64) -> Vec<Node> {
        let mut out = vec![Node::new(format!("{ns}::Processes:running")).set("members", J::Array(self.members().into_iter().map(J::String).collect())).meta("os:process", now)];
        for (key, j) in &self.map {
            let mask = |s: String| -> String { j.secrets.iter().fold(s, |s, k| s.replace(k.as_str(), "***")) };
            let out_s = mask(String::from_utf8_lossy(&j.out.lock().unwrap_or_else(|e| e.into_inner())).into_owned());
            let err_s = mask(String::from_utf8_lossy(&j.err.lock().unwrap_or_else(|e| e.into_inner())).into_owned());
            let mut n = Node::new(format!("{ns}::Process:{key}"))
                .set("argv", J::Array(j.spec.argv.iter().map(|a| json!(a)).collect()))
                .set("cwd", j.spec.cwd.clone())
                .set("status", j.status.clone())
                .set("running", j.running());
            if let Some(t) = j.started { n = n.set("started", t); }
            // what a program has not produced yet is not published: the seat reads it as pending (the names are listed by `meta_node`), and `wait_s` says how long it may take
            if j.running() { n = n.set("wait_s", j.spec.timeout_s); } else if j.status != "created" {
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

    fn jobs() -> Jobs { Jobs::new(8, 4096, 30.0) }
    fn reap_all(j: &mut Jobs) { for _ in 0..50 { j.reap(1.0); std::thread::sleep(Duration::from_millis(20)); } }
    fn node(j: &Jobs, eid: &str) -> Vec<(String, J)> { j.nodes("os", 1.0).into_iter().find(|n| n.eid == eid).map(|n| n.props).unwrap_or_default() }
    fn prop(j: &Jobs, key: &str, p: &str) -> J { node(j, &format!("os::Process:{key}")).into_iter().find(|(k, _)| k == p).map(|(_, v)| v).unwrap_or(J::Null) }
    /// Describe a program and attach it to the running processes.
    fn run(j: &mut Jobs, key: &str, props: J) -> Option<String> {
        if let Some(why) = j.create(key, &props) { return Some(why); }
        let mut m = j.members(); m.push(key.to_string());
        j.set_members(&json!(m), 1.0)
    }

    #[test]
    fn creating_a_process_runs_nothing_attaching_it_runs_it() {
        let mut j = jobs();
        assert!(j.create("e", &json!({"argv":["/bin/echo","hi"]})).is_none());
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
        let mut j = Jobs::new(1, 4096, 30.0);
        assert!(run(&mut j, "a", json!({"argv":["/bin/echo","a"]})).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "a", "status"), "exited");
        assert!(run(&mut j, "b", json!({"argv":["/bin/echo","b"]})).is_none(), "a finished job must not hold the only job slot");
        reap_all(&mut j);
        assert_eq!(prop(&j, "b", "status"), "exited");
        assert!(run(&mut j, "c", json!({"argv":["/bin/sleep","30"]})).is_none());
        assert!(run(&mut j, "d", json!({"argv":["/bin/sleep","30"]})).expect("over the cap").contains("max_jobs"));
        assert_eq!(prop(&j, "d", "status"), "created", "a refused attach changes nothing");
        assert!(j.set_members(&json!([]), 1.0).is_none());
    }

    #[test]
    fn stdin_text_and_a_process_pipe_are_fed_then_closed() {
        let mut j = jobs();
        assert!(run(&mut j, "a", json!({"argv":["/bin/echo","piped"]})).is_none());
        reap_all(&mut j);
        assert!(run(&mut j, "b", json!({"argv":["/bin/cat"],"stdin_from":{"process":"a"}})).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "b", "output"), "piped\n");
        assert!(run(&mut j, "c", json!({"argv":["/bin/cat"],"stdin":"given"})).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "c", "output"), "given\n");
    }

    #[test]
    fn timeout_kills_the_group_and_leaving_the_running_processes_stops_it() {
        let mut j = jobs();
        assert!(run(&mut j, "t", json!({"argv":["/bin/sleep","30"],"timeout_s":0.05})).is_none());
        std::thread::sleep(Duration::from_millis(250));
        j.reap(2.0);
        assert_eq!(prop(&j, "t", "status"), "timeout");
        assert!(run(&mut j, "s", json!({"argv":["/bin/sleep","30"]})).is_none());
        assert!(j.set_members(&json!([]), 1.0).is_none(), "detached: stopped");
        std::thread::sleep(Duration::from_millis(100));
        j.reap(2.0);
        assert_eq!(prop(&j, "s", "status"), "stopped");
        assert!(prop(&j, "s", "finished") != J::Null, "the entity stays readable");
    }

    #[test]
    fn a_signal_and_an_input_are_entities_that_say_what_happened_to_them() {
        let mut j = jobs();
        assert!(run(&mut j, "c", json!({"argv":["/bin/cat"]})).is_none());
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
    fn argv_is_required_and_a_finished_process_is_one_shot() {
        let mut j = jobs();
        assert!(j.create("x", &json!({"cmd":"echo hi"})).is_some(), "a string cmd is refused: no shell");
        assert!(j.create("x", &json!({"argv":[]})).is_some());
        assert!(j.set_members(&json!(["x"]), 1.0).expect("nothing to attach").contains("no Process"));
        assert!(run(&mut j, "e", json!({"argv":["/bin/echo","first"]})).is_none());
        reap_all(&mut j);
        let why = j.set_members(&json!(["e"]), 2.0).expect("a finished Process cannot be attached again");
        assert!(why.contains("one-shot"), "{why}");
        assert!(j.create("e", &json!({"argv":["/bin/echo","second"]})).is_some(), "the key is taken");
        assert_eq!(prop(&j, "e", "output"), "first\n", "the first result is not overwritten");
        assert!(j.delete("e").is_none(), "a finished Process can be removed");
        assert!(run(&mut j, "e", json!({"argv":["/bin/echo","third"]})).is_none(), "the removed key is new again");
        reap_all(&mut j);
        assert_eq!(prop(&j, "e", "output"), "third\n");
    }

    #[test]
    fn a_running_process_is_removed_from_the_running_ones_first() {
        let mut j = jobs();
        assert!(run(&mut j, "r", json!({"argv":["/bin/sleep","30"]})).is_none());
        assert!(j.delete("r").expect("running").contains("Processes:running"));
        assert!(j.set_members(&json!([]), 1.0).is_none());
    }

    #[test]
    fn a_running_program_withholds_what_it_has_not_produced_and_says_how_long_it_may_take() {
        let mut j = jobs();
        assert!(run(&mut j, "w", json!({"argv":["/bin/sleep","0.4"],"timeout_s":40.0})).is_none());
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
        assert!(run(&mut j, "e", json!({"argv":["/bin/echo","gone"]})).is_none());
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
        assert!(run(&mut j, "f", json!({"argv":["/bin/echo","to-file"],"stdout_to":f.to_str().unwrap()})).is_none());
        reap_all(&mut j);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "to-file\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
