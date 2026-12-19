//! The Process component: the OS peer's existing `Process` entities made writable. A Process is a program launched by argv (never a shell), monitored by
//! its status/pid/rc/output, and controlled by stop/signal/stdin. One entity per managed process under `<ns>::Process:<key>`; the observed processes
//! (`Process:<pid>@<start>`) stay read-only beside them. The bridge forwards a seat write here and publishes the props back.
use crate::observe::Node;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Job {
    argv: Vec<String>,
    cwd: String,
    child: Option<Child>,
    pid: Option<i32>,
    stdin: Option<ChildStdin>,
    out: Arc<Mutex<Vec<u8>>>,
    err: Arc<Mutex<Vec<u8>>>,
    stdout_to: Option<String>,
    secrets: Vec<String>,
    status: String,
    timed_out: bool,
    stopped: bool,
    rc: Option<i64>,
    started: f64,
    finished: Option<f64>,
    deadline: Option<Instant>,
    /// how long the program may run: what the seat is told to wait (`wait_s`) while it does
    timeout_s: f64,
    spawn_result: Option<J>,
    stop_result: Option<J>,
    signal_result: Option<J>,
    stdin_result: Option<J>,
    refused: Option<String>,
}

pub struct Jobs {
    map: BTreeMap<String, Job>,
    cap: usize,
    out_cap: usize,
    run_timeout_s: f64,
    /// How long a finished job (and its Process entity) is kept for reading. 0 keeps it for ever.
    keep_finished_s: f64,
}

fn receipt(id: &str, status: &str, head: &str) -> J { json!({"id": id, "status": status, "rc": if status == "ok" { 0 } else { 2 }, "head": head}) }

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

    /// A forwarded write to `<ns>::Process:<key>`: spawn / stop / signal / stdin. `None` accepted; `Some(why)` is the refusal receipt.
    /// A Process entity is ONE-SHOT: once its program has exited (or timed out), every write is refused loudly, so the caller
    /// makes a new entity for the next spawn instead of hiding a stale output under the old id. `retire` is the one exception:
    /// it removes the finished entity (the bridge then retires its cells); a running one must be stopped first.
    pub fn exec(&mut self, key: &str, prop: &str, value: &J, now: f64) -> Option<String> {
        self.reap(now);
        if let Some(j) = self.map.get(key) {
            if j.finished.is_some() || j.child.is_none() {
                if prop == "retire" { self.map.remove(key); return None; }
                let rc = j.rc.map(|c| c.to_string()).unwrap_or_else(|| "none".into());
                let why = format!("refused: Process {key} has finished (status {}, rc {rc}); a Process entity is one-shot: create a NEW Process:<key> for the next spawn and retire this one", j.status);
                if let Some(j) = self.map.get_mut(key) { j.refused = Some(why.clone()); }
                return Some(why);
            }
        }
        let r = match prop {
            "spawn" => self.spawn(key, value, now),
            "stop" => self.stop(key, value),
            "signal" => self.signal(key, value),
            "stdin" => self.write_stdin(key, value),
            "retire" => match self.map.get(key) {
                Some(j) if j.child.is_some() => Err(format!("refused: Process {key} is still running; stop it before retiring it")),
                Some(_) => { self.map.remove(key); Ok(()) }
                None => Err(format!("refused: no Process {key} to retire")),
            },
            _ => Err(format!("Process {key}: .{prop} is not writable (spawn, stop, signal, stdin, retire)")),
        };
        match &r {
            Err(why) => { if let Some(j) = self.map.get_mut(key) { j.refused = Some(why.clone()); } }
            Ok(()) => { if let Some(j) = self.map.get_mut(key) { j.refused = None; } }
        }
        r.err()
    }

    fn spawn(&mut self, key: &str, value: &J, now: f64) -> Result<(), String> {
        // tolerate a double-encoded object (some models send the spawn value as a JSON string)
        let parsed = if let J::String(s) = value { serde_json::from_str::<J>(s).ok().filter(|v| v.is_object()) } else { None };
        let value = parsed.as_ref().unwrap_or(value);
        let argv: Vec<String> = value.get("argv").and_then(J::as_array).map(|a| a.iter().filter_map(J::as_str).map(expand_home).collect()).unwrap_or_default();
        if argv.is_empty() { return Err(format!("Process {key}: spawn needs `argv` (a non-empty list of strings; there is no shell)")); }
        if self.map.get(key).map(|j| j.child.is_some()).unwrap_or(false) { return Err(format!("Process {key} is running: stop it before spawning it again")); }
        let running = self.map.values().filter(|j| j.child.is_some()).count();
        if running >= self.cap { return Err("too many processes (the owner's max_jobs)".into()); }
        let cwd = expand_home(value.get("cwd").and_then(J::as_str).unwrap_or("."));
        let timeout_s = value.get("timeout_s").and_then(J::as_f64).unwrap_or(self.run_timeout_s).max(0.05);
        let stdin_text = value.get("stdin").and_then(J::as_str).map(str::to_string);
        let stdin_from = value.get("stdin_from");
        let stdout_to = value.get("stdout_to").and_then(J::as_str).map(expand_home);

        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]).current_dir(&cwd);
        // stdout: a file (the output goes there) or piped and collected
        let (out, err) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        if let Some(p) = &stdout_to {
            let f = std::fs::File::create(p).map_err(|e| format!("Process {key}: stdout_to {p}: {e}"))?;
            cmd.stdout(Stdio::from(f));
        } else { cmd.stdout(Stdio::piped()); }
        cmd.stderr(Stdio::piped());
        // stdin: a text, a finished Process's output, a file, or kept open for later `.stdin` writes
        let initial: Option<Vec<u8>> = if let Some(t) = &stdin_text { let mut b = t.clone().into_bytes(); b.push(b'\n'); Some(b) } else { match stdin_from {
            Some(j) if j.get("process").and_then(J::as_str).is_some() => {
                let p = j["process"].as_str().unwrap();
                let src = self.map.get(p).ok_or_else(|| format!("Process {key}: stdin_from names no process {p:?}"))?;
                if src.child.is_some() { return Err(format!("Process {key}: stdin_from {p:?} is still running: wait for it (or redirect its stdout_to a file)")); }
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
        if let Some(o) = value.get("env_from").and_then(J::as_object) {
            for (k, var) in o {
                let Some(var) = var.as_str() else { continue };
                match std::env::var(var) {
                    Ok(v) => { if v.chars().count() >= 16 { secrets.push(v.clone()); } cmd.env(k, v); }
                    Err(_) => return Err(format!("Process {key}: environment variable {var} is not set (for {k})")),
                }
            }
        }
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().map_err(|e| format!("Process {key}: cannot start {:?}: {e}", argv[0]))?;
        let pid = child.id() as i32;
        if let Some(o) = child.stdout.take() { drain(o, out.clone()); }
        if let Some(e) = child.stderr.take() { drain(e, err.clone()); }
        let mut stdin = child.stdin.take();
        if let Some(bytes) = initial {
            if let Some(s) = stdin.as_mut() { let _ = s.write_all(&bytes); }
            stdin = None;   // end of input: the program sees EOF
        }
        let started = now;
        self.map.insert(key.to_string(), Job {
            argv, cwd, secrets, child: Some(child), pid: Some(pid), stdin, out, err, stdout_to,
            status: "running".into(), timed_out: false, stopped: false, rc: None, started, finished: None,
            deadline: Some(Instant::now() + Duration::from_secs_f64(timeout_s)), timeout_s,
            spawn_result: Some(receipt(value.get("id").and_then(J::as_str).unwrap_or(""), "ok", &format!("started pid {pid}"))),
            stop_result: None, signal_result: None, stdin_result: None, refused: None,
        });
        Ok(())
    }

    fn pid_of(j: &Job) -> Result<i32, String> { j.pid.ok_or_else(|| "the process never started".into()) }

    fn stop(&mut self, key: &str, value: &J) -> Result<(), String> {
        let j = self.map.get_mut(key).ok_or_else(|| format!("no Process {key}: spawn it first"))?;
        let id = value.get("id").and_then(J::as_str).unwrap_or("").to_string();
        if j.child.is_none() { return Err(format!("Process {key} is not running")); }
        let pid = Self::pid_of(j)?;
        unsafe { libc::kill(-pid, libc::SIGKILL); }
        j.stopped = true;
        j.stop_result = Some(receipt(&id, "ok", "sent SIGKILL to the process group"));
        Ok(())
    }

    fn signal(&mut self, key: &str, value: &J) -> Result<(), String> {
        let j = self.map.get_mut(key).ok_or_else(|| format!("no Process {key}: spawn it first"))?;
        let id = value.get("id").and_then(J::as_str).unwrap_or("").to_string();
        let sig = value.get("sig").and_then(J::as_i64).or_else(|| value.get("signal").and_then(J::as_i64)).unwrap_or(libc::SIGTERM as i64) as i32;
        if j.child.is_none() { return Err(format!("Process {key} is not running")); }
        let pid = Self::pid_of(j)?;
        let ok = unsafe { libc::kill(-pid, sig) } == 0;
        j.signal_result = Some(receipt(&id, if ok { "ok" } else { "error" }, &format!("signal {sig} to the process group")));
        if ok { Ok(()) } else { Err(format!("Process {key}: signal {sig}: {}", std::io::Error::last_os_error())) }
    }

    fn write_stdin(&mut self, key: &str, value: &J) -> Result<(), String> {
        let j = self.map.get_mut(key).ok_or_else(|| format!("no Process {key}: spawn it first"))?;
        let id = value.get("id").and_then(J::as_str).unwrap_or("").to_string();
        let text = value.get("text").and_then(J::as_str).unwrap_or("");
        match j.stdin.as_mut() {
            Some(s) => { s.write_all(text.as_bytes()).and_then(|_| s.write_all(b"\n")).and_then(|_| s.flush()).map_err(|e| format!("Process {key}: stdin: {e}"))?; }
            None => return Err(format!("Process {key}: its input is closed (spawn it with `stdin` absent to keep it open)")),
        }
        j.stdin_result = Some(receipt(&id, "ok", "wrote to the input"));
        Ok(())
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

    /// The Process nodes this turn: one per job, with its monitor/control state and the latest receipts.
    pub fn nodes(&self, ns: &str, now: f64) -> Vec<Node> {
        let mut out = Vec::new();
        for (key, j) in &self.map {
            let mask = |s: String| -> String { j.secrets.iter().fold(s, |s, k| s.replace(k.as_str(), "***")) };
            let out_s = mask(String::from_utf8_lossy(&j.out.lock().unwrap_or_else(|e| e.into_inner())).into_owned());
            let err_s = mask(String::from_utf8_lossy(&j.err.lock().unwrap_or_else(|e| e.into_inner())).into_owned());
            let mut n = Node::new(format!("{ns}::Process:{key}"))
                .set("argv", J::Array(j.argv.iter().map(|a| json!(a)).collect()))
                .set("cwd", j.cwd.clone())
                .set("status", j.status.clone())
                .set("running", j.child.is_some())
                .set("started", j.started)
                .set("refused", j.refused.clone().map(J::String).unwrap_or(J::Null));
            // what a program has not produced yet is not published: the seat reads it as pending (the names are listed by `meta_node`), and `wait_s` says how long it may take
            if j.child.is_some() { n = n.set("wait_s", j.timeout_s); } else {
                n = n.set("finished", j.finished)
                    .set("output", cut_middle(&out_s, self.out_cap))
                    .set("errors", cut_middle(&err_s, self.out_cap))
                    .set("output_bytes", out_s.len() as u64)
                    .set("errors_bytes", err_s.len() as u64);
                if let Some(c) = j.rc { n = n.set("rc", c); }
            }
            if let Some(p) = j.pid { n = n.set("pid", p); }
            if let Some(p) = &j.stdout_to { n = n.set("stdout_to", p.clone()); }
            for (k, v) in [("spawn_result", &j.spawn_result), ("stop_result", &j.stop_result), ("signal_result", &j.signal_result), ("stdin_result", &j.stdin_result)] {
                if let Some(v) = v { n = n.set(k, v.clone()); }
            }
            out.push(n.meta("os:process", now));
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
    fn prop(j: &Jobs, key: &str, p: &str) -> J {
        j.nodes("os", 1.0).into_iter().find(|n| n.eid == format!("os::Process:{key}")).and_then(|n| n.props.into_iter().find(|(k, _)| k == p).map(|(_, v)| v)).unwrap_or(J::Null)
    }

    #[test]
    fn a_program_runs_by_argv_and_is_monitored() {
        let mut j = jobs();
        assert!(j.exec("e", "spawn", &json!({"id":"1","argv":["/bin/echo","hi"]}), 1.0).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "e", "status"), "exited");
        assert_eq!(prop(&j, "e", "rc"), 0);
        assert_eq!(prop(&j, "e", "output"), "hi\n");
        assert_eq!(prop(&j, "e", "running"), false);
    }

    #[test]
    fn max_jobs_counts_running_processes_not_finished_ones() {
        let mut j = Jobs::new(1, 4096, 30.0);
        assert!(j.exec("a", "spawn", &json!({"id":"1","argv":["/bin/echo","a"]}), 1.0).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "a", "status"), "exited");
        assert!(j.exec("b", "spawn", &json!({"id":"2","argv":["/bin/echo","b"]}), 1.0).is_none(), "a finished job must not hold the only job slot");
        reap_all(&mut j);
        assert_eq!(prop(&j, "b", "status"), "exited");
    }

    #[test]
    fn stdin_text_and_a_process_pipe_are_fed_then_closed() {
        let mut j = jobs();
        assert!(j.exec("a", "spawn", &json!({"id":"1","argv":["/bin/echo","piped"]}), 1.0).is_none());
        reap_all(&mut j);
        assert!(j.exec("b", "spawn", &json!({"id":"2","argv":["/bin/cat"],"stdin_from":{"process":"a"}}), 1.0).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "b", "output"), "piped\n");
        assert!(j.exec("c", "spawn", &json!({"id":"3","argv":["/bin/cat"],"stdin":"given"}), 1.0).is_none());
        reap_all(&mut j);
        assert_eq!(prop(&j, "c", "output"), "given\n");
    }

    #[test]
    fn timeout_and_stop_kill_the_group() {
        let mut j = jobs();
        assert!(j.exec("t", "spawn", &json!({"id":"1","argv":["/bin/sleep","30"],"timeout_s":0.05}), 1.0).is_none());
        std::thread::sleep(Duration::from_millis(250));
        j.reap(2.0);
        assert_eq!(prop(&j, "t", "status"), "timeout");
        assert!(j.exec("s", "spawn", &json!({"id":"2","argv":["/bin/sleep","30"]}), 1.0).is_none());
        assert!(j.exec("s", "stop", &json!({"id":"3"}), 1.0).is_none());
        std::thread::sleep(Duration::from_millis(100));
        j.reap(2.0);
        assert_eq!(prop(&j, "s", "status"), "stopped");
    }

    #[test]
    fn argv_is_required_and_unknown_verbs_are_refused() {
        let mut j = jobs();
        assert!(j.exec("x", "spawn", &json!({"id":"1","cmd":"echo hi"}), 1.0).is_some(), "a string cmd is refused: no shell");
        assert!(j.exec("x", "spawn", &json!({"id":"1","argv":[]}), 1.0).is_some());
        assert!(j.exec("x", "frobnicate", &json!({}), 1.0).is_some());
    }

    #[test]
    fn a_running_program_withholds_what_it_has_not_produced_and_says_how_long_it_may_take() {
        let mut j = jobs();
        assert!(j.exec("w", "spawn", &json!({"id":"1","argv":["/bin/sleep","0.4"],"timeout_s":40.0}), 1.0).is_none());
        let names = |j: &Jobs| -> Vec<String> { j.nodes("os", 1.0).into_iter().find(|n| n.eid == "os::Process:w").unwrap().props.into_iter().map(|(k, _)| k).collect() };
        for n in ["output", "errors", "rc", "finished", "output_bytes", "errors_bytes"] { assert!(!names(&j).contains(&n.to_string()), "{n} is not there while it runs"); }
        assert_eq!(prop(&j, "w", "status"), "running");
        assert_eq!(prop(&j, "w", "wait_s"), 40.0, "the owner says how long its answer may take");
        for _ in 0..100 { j.reap(1.0); if prop(&j, "w", "status") != "running" { break; } std::thread::sleep(Duration::from_millis(20)); }
        for n in ["output", "errors", "rc", "finished"] { assert!(names(&j).contains(&n.to_string()), "{n} is there once it has ended"); }
        assert!(!names(&j).contains(&"wait_s".to_string()), "nothing is awaited any more");
    }

    #[test]
    fn a_finished_process_is_one_shot_and_refuses_reuse_loudly() {
        let mut j = jobs();
        assert!(j.exec("e", "spawn", &json!({"id":"1","argv":["/bin/echo","first"]}), 1.0).is_none());
        reap_all(&mut j);
        let why = j.exec("e", "spawn", &json!({"id":"2","argv":["/bin/echo","second"]}), 2.0).expect("a finished Process refuses a new spawn");
        assert!(why.contains("one-shot") && why.contains("NEW Process"), "{why}");
        assert_eq!(prop(&j, "e", "output"), "first\n", "the first result is not overwritten");
        assert!(prop(&j, "e", "refused").as_str().unwrap_or("").contains("one-shot"), "the refusal is readable on the entity");
        assert!(j.exec("e", "stop", &json!({"id":"2"}), 2.0).expect("a finished Process refuses stop").contains("one-shot"));
        assert!(j.exec("e", "stdin", &json!({"id":"2","text":"x"}), 2.0).expect("a finished Process refuses stdin").contains("one-shot"));
        assert!(j.exec("e", "retire", &json!(true), 2.0).is_none(), "a finished Process can be retired");
        assert!(j.exec("e", "spawn", &json!({"id":"3","argv":["/bin/echo","third"]}), 3.0).is_none(), "the retired key is new again");
        reap_all(&mut j);
        assert_eq!(prop(&j, "e", "output"), "third\n");
    }

    #[test]
    fn a_finished_process_is_garbage_collected_after_the_keep_window() {
        let mut j = jobs().keep_finished_s(0.01);
        assert!(j.exec("e", "spawn", &json!({"id":"1","argv":["/bin/echo","gone"]}), 1.0).is_none());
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
        assert!(j.exec("f", "spawn", &json!({"id":"1","argv":["/bin/echo","to-file"],"stdout_to":f.to_str().unwrap()}), 1.0).is_none());
        reap_all(&mut j);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "to-file\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
