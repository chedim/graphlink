//! The mind's shell (#1143): the model asks for a command with `<sh>..</sh>` in its reply; the mind runs it through the OS peer's ONE open shell, `<os>::Shell:main`, and takes the answer into the
//! next window ONCE. The mind is a peer of the SEAT, not of the OS peer, so it reaches the shell the way the seat does: by a clifflet the seat runs (`membrane::Cliff:<ns>:<id>.code`, the seat's runner
//! for peers): one that WRITES `.cmd = {'id': <ours>, 'text': <the line>}` and, until the shell has answered, ones that READ `.done` (and the OS peer's link, `Vm:<os>`). The answer is the cell
//! `done` = `{id, seq, out, err, rc}` of the line that last finished: it is OURS when its `id` is. Every clifflet is retired when it has answered, so nothing of the shell stays in the seat's graph,
//! and the answer is held here only until a window has shown it. Sans-I/O: `step` is given a reader of the seat's cells (the clifflets' `result` and `error`) and returns the ops to send.
use graphlink_core::frame::Op;
use serde_json::{json, Value as J};
use std::collections::VecDeque;

/// The `<sh>` blocks of a reply, in order, trimmed; an empty or unclosed block is nothing.
pub fn extract_sh(reply: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = reply;
    while let Some(open) = rest.find("<sh>") {
        let after = &rest[open + 4..];
        let Some(close) = after.find("</sh>") else { break };
        let cmd = after[..close].trim();
        if !cmd.is_empty() { out.push(cmd.to_string()); }
        rest = &after[close + 5..];
    }
    out
}

/// `s` as a c1f single-quoted text: `\`, `'`, and the newline, tab and return are escaped.
pub fn c1f_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('\'');
    for c in s.chars() {
        match c { '\\' => o.push_str("\\\\"), '\'' => o.push_str("\\'"), '\n' => o.push_str("\\n"), '\t' => o.push_str("\\t"), '\r' => o.push_str("\\r"), c => o.push(c) }
    }
    o.push('\'');
    o
}

/// What a command said (or why it did not run).
#[derive(Clone, Debug)]
struct Answer { cmd: String, out: String, err: String, rc: Option<i64>, note: Option<String> }

struct Active { id: String, cmd: String, wrote_by: String, wrote: bool, reading: Option<String> }

pub struct Sh {
    /// the OS peer's namespace (`<os>::Shell:main`) and ours (the clifflets are `membrane::Cliff:<ns>:<id>`)
    os: String,
    ns: String,
    queue: VecDeque<String>,
    active: Option<Active>,
    answers: Vec<Answer>,
    /// numbers the clifflets and the commands
    n: u64,
    /// makes ids unique across restarts of the mind (a clifflet of an earlier run may still be on the seat)
    epoch: u128,
}

impl Sh {
    pub fn new(os_ns: &str, ns: &str) -> Sh {
        let epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        Sh { os: os_ns.into(), ns: ns.into(), queue: VecDeque::new(), active: None, answers: Vec::new(), n: 0, epoch }
    }

    pub fn push(&mut self, cmds: Vec<String>) { self.queue.extend(cmds); }
    /// A command is waiting for its turn or for its answer.
    pub fn busy(&self) -> bool { self.active.is_some() || !self.queue.is_empty() }
    /// The command line in flight (the status shows it), `None` when the shell is idle at the prompt.
    pub fn current(&self) -> Option<&str> { self.active.as_ref().map(|a| a.cmd.as_str()) }
    /// Answers are waiting to be shown (and nothing is left to run).
    pub fn has_answers(&self) -> bool { !self.busy() && !self.answers.is_empty() }

    fn eid(&self) -> String { format!("{}::Shell:main", self.os) }
    fn next_cliff(&mut self, what: &str) -> String { self.n += 1; format!("membrane::Cliff:{}:{what}{:x}x{}", self.ns, self.epoch, self.n) }
    fn write(&mut self, id: String, code: String) -> Op { Op::Wr { wid: format!("w-{}", id.rsplit(':').next().unwrap_or("")), id, prop: "code".into(), value: json!(code) } }
    fn retire(&self, id: &str) -> Op { Op::Wr { wid: format!("x-{}", id.rsplit(':').next().unwrap_or("")), id: id.into(), prop: "retire".into(), value: json!(true) } }
    fn finish(&mut self, cmd: String, out: String, err: String, rc: Option<i64>, note: Option<String>) { self.active = None; self.answers.push(Answer { cmd, out, err, rc, note }); }

    /// One turn of the shell: start the next command, or see whether the clifflet that is out has answered. `read(eid, prop)` is the latest value of a cell of the seat.
    pub fn step(&mut self, read: &dyn Fn(&str, &str) -> Option<J>) -> Vec<Op> {
        let mut ops = Vec::new();
        if self.active.is_none() {
            let Some(cmd) = self.queue.pop_front() else { return ops };
            self.n += 1;
            let id = format!("k{:x}x{}", self.epoch, self.n);
            let cliff = self.next_cliff("sw");
            let code = format!("({}).cmd = {{'id': {}, 'text': {}}}", c1f_text(&self.eid()), c1f_text(&id), c1f_text(&cmd));
            ops.push(self.write(cliff.clone(), code));
            self.active = Some(Active { id, cmd, wrote_by: cliff, wrote: false, reading: None });
            return ops;
        }
        let (aid, cmd, wrote_by, wrote, mut reading) = { let a = self.active.as_ref().unwrap(); (a.id.clone(), a.cmd.clone(), a.wrote_by.clone(), a.wrote, a.reading.clone()) };
        if !wrote {
            if let Some(e) = read(&wrote_by, "error").filter(|e| !e.is_null()) {
                ops.push(self.retire(&wrote_by));
                self.finish(cmd, String::new(), String::new(), None, Some(format!("the command was not sent: {}", e.as_str().map(String::from).unwrap_or_else(|| e.to_string()))));
                return ops;
            } else if read(&wrote_by, "result").is_some() {
                ops.push(self.retire(&wrote_by));
                self.active.as_mut().unwrap().wrote = true;
            } else { return ops; }
        } else if let Some(r) = reading.clone() {
            if let Some(e) = read(&r, "error").filter(|e| !e.is_null()) {
                ops.push(self.retire(&r));
                self.finish(cmd, String::new(), String::new(), None, Some(format!("the answer could not be read: {}", e.as_str().map(String::from).unwrap_or_else(|| e.to_string()))));
                return ops;
            }
            let Some(v) = read(&r, "result") else { return ops };
            ops.push(self.retire(&r));
            let (done, link) = (v.get(0).cloned().unwrap_or(J::Null), v.get(1).and_then(J::as_str).unwrap_or(""));
            if link != "up" {
                self.finish(cmd, String::new(), String::new(), None, Some(format!("the OS peer is not up (its link is {link:?}): the command may not have run")));
                return ops;
            } else if done.get("id").and_then(J::as_str) == Some(aid.as_str()) {
                let s = |k: &str| done.get(k).and_then(J::as_str).unwrap_or("").to_string();
                self.finish(cmd, s("out"), s("err"), done.get("rc").and_then(J::as_i64), None);
                return ops;
            }
            reading = None;   // not ours yet: ask again
        }
        if reading.is_none() {
            let cliff = self.next_cliff("sr");
            let code = format!("[${{{}}}[{}], ${{{}}}['link']]", c1f_text(&self.eid()), c1f_text("done"), c1f_text(&format!("Vm:{}", self.os)));
            ops.push(self.write(cliff.clone(), code));
            self.active.as_mut().unwrap().reading = Some(cliff);
        }
        ops
    }

    /// The answers, rendered as c1f comments for the model's window, ONCE: they are gone from here when taken. `None` while a command is still to run, or when there is nothing to show.
    pub fn take_window(&mut self) -> Option<String> {
        if !self.has_answers() { return None; }
        let mut o = String::new();
        for a in self.answers.drain(..) {
            o.push_str(&format!("-- shell: $ {}\n", a.cmd.replace('\n', "\n--          ")));
            match (&a.note, a.rc) {
                (Some(n), _) => o.push_str(&format!("-- {n}\n")),
                (None, rc) => {
                    o.push_str(&format!("-- exit code {}\n", rc.map(|c| c.to_string()).unwrap_or_else(|| "unknown".into())));
                    for (label, text) in [("stdout", &a.out), ("stderr", &a.err)] {
                        if text.is_empty() { o.push_str(&format!("-- ({label} empty)\n")); } else { o.push_str(&format!("-- {label}:\n")); for l in text.lines() { o.push_str(&format!("-- {l}\n")); } }
                    }
                }
            }
        }
        Some(o)
    }
}
