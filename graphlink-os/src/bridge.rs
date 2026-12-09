//! The turn of the bridge: the observer's nodes into the peer's cells (only what changed is written; a node that is gone is retired), AND the ONE writable thing the host offers -- its SHELL.
//! The seat drives the shell by writing `<ns>::Shell:main.cmd = '<a line>'` (forwarded over the link): the bridge writes the line to the peer's persistent `bash` and, on the next turns,
//! publishes what it said as `<ns>::Shell:main.out/.err/.rc`. Every other write is refused (the rest of the reading is live). Nothing is read from the seat.
use crate::observe::{Node, Source};
use crate::peer::Peer;
use crate::shell::Shell;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use crate::shell::Said;
use serde_json::{json, Value as J};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    sources: Vec<Box<dyn Source>>,
    warned: HashSet<String>,
    shell: Option<Shell>,
    /// the lines handed to the shell and not answered, in order: (the sequence number, the writer's id for it)
    pending: VecDeque<(i64, String)>,
    /// how long one line may run before its processes are signalled (the seat is otherwise left waiting for ever on a line that never ends)
    line_timeout: Duration,
    /// the line at the front of `pending` and when it started, and the one already signalled (so it is not signalled every turn)
    running_since: Option<(i64, Instant)>,
    signalled: Option<i64>,
    /// the sequence of the last line numbered: it starts at the wall clock (milliseconds), so a peer that started later numbers later and a reader waiting for a line never mistakes an old answer for its own
    seq: i64,
    /// the most bytes of one line's stdout and of its stderr that are published (the owner's number: a long output is cut in the middle and says so)
    cap: usize,
    /// what the last answered line said (the cells show it until the next answer replaces it): `{id, seq, out, err, rc}`
    last: Option<J>,
    /// the props last PUBLISHED per eid: a node whose settled props (all but `observed_at`) did not move is not republished, so the feed does not churn every turn.
    seen: HashMap<String, Vec<(String, J)>>,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, sources: Vec<Box<dyn Source>>) -> Bridge {
        let shell = match Shell::open("bash") { Ok(s) => Some(s), Err(e) => { eprintln!("graphlink-os: no shell: {e}"); None } };
        let seq = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        Bridge { peer, ns: ns.to_string(), sources, warned: HashSet::new(), shell, pending: VecDeque::new(), line_timeout: Duration::from_secs(60), running_since: None, signalled: None, seq, cap: usize::MAX, last: None, seen: HashMap::new() }
    }

    /// The most bytes of one line's stdout (and of its stderr) that are published.
    pub fn with_shell_cap(mut self, bytes: usize) -> Bridge { self.cap = bytes; self }

    /// How long one line may run before the bridge signals its processes (so a line that never ends does not leave the seat waiting for ever).
    pub fn with_line_timeout(mut self, d: Duration) -> Bridge { self.line_timeout = d; self }

    fn shell_eid(&self) -> String { format!("{}::Shell:main", self.ns) }

    /// One turn: take what the seat sent (a `cmd` write runs the shell; anything else is refused), and once the link is open make the cells say what the host says now.
    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let seen = self.peer.before();
        let events = self.peer.poll()?;
        for e in &events {
            if let Event::Op(Op::Wr { wid, id, prop, value }) = e {
                let refused = self.exec(id, prop, value);
                self.peer.reply(wid, refused)?;
            }
        }
        if self.peer.is_open() { self.watch_timeout(); self.sync(now); }
        if let Err(e) = self.peer.after(seen) { self.warn("reclaim", &format!("reclaiming slots: {e}")); }
        Ok(())
    }

    /// A line that runs past the owner's time: signal the processes of the line at the front of `pending` (the shell's children, never the shell), ONCE, so the shell finishes the line (with what it
    /// said and the signal's code) and the seat is answered instead of waiting for ever.
    fn watch_timeout(&mut self) {
        let now = Instant::now();
        let Some(&(seq, _)) = self.pending.front() else { self.running_since = None; self.signalled = None; return; };
        if self.running_since.map(|(s, _)| s) != Some(seq) { self.running_since = Some((seq, now)); self.signalled = None; }
        let since = self.running_since.map(|(_, t)| t).unwrap_or(now);
        if self.signalled == Some(seq) { return; }
        if now.duration_since(since) >= self.line_timeout {
            self.signalled = Some(seq);
            if let Some(pid) = self.shell.as_ref().map(Shell::pid) {
                let _ = std::process::Command::new("pkill").args(["-TERM", "-P", &pid.to_string()]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
                self.warn("timeout", &format!("a shell line ran past {} s: its processes were signalled; it is answered with what it said", self.line_timeout.as_secs()));
            }
        }
    }

    /// A forwarded write: the shell runs a `cmd` line (the receipt is `ok`); the answer is published on later turns. `cmd` is a text (a line), or `{"id": <text>, "text": <the line>}` -- the id comes
    /// back on the answer (`done.id`), so a writer finds ITS line's answer whatever else the shell did. Any other write is refused (this is a live reading).
    fn exec(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        if id == self.shell_eid() && prop == "cmd" {
            self.seq += 1;
            let (text, wid) = match value {
                J::String(t) => (t.clone(), format!("c{}", self.seq)),
                J::Object(o) => match (o.get("text").and_then(J::as_str), o.get("id")) {
                    (Some(t), Some(J::String(i))) if !i.is_empty() => (t.to_string(), i.clone()),
                    (Some(t), None) => (t.to_string(), format!("c{}", self.seq)),
                    _ => return Some("Shell cmd must be a text, or {id: <text>, text: <the line>}".into()),
                },
                _ => return Some("Shell cmd must be a text, or {id: <text>, text: <the line>}".into()),
            };
            // the pipe is always there: a shell that is gone (or never opened) is opened again by this write; what the dead one still owed is answered first
            self.reap();
            if !self.shell.as_ref().map(Shell::alive).unwrap_or(false) {
                match Shell::open("bash") { Ok(s) => self.shell = Some(s), Err(e) => return Some(format!("no shell is open on this host: {e}")) }
            }
            // a line that does not parse is answered with the parser's words and never reaches the shell
            if let Err(why) = Shell::parses(&text) {
                self.answer(self.seq, wid, String::new(), why, 2);
                return None;
            }
            let Some(shell) = self.shell.as_ref() else { return Some("no shell is open on this host".into()) };
            if let Err(e) = shell.run(self.seq, &text) { return Some(e); }
            self.pending.push_back((self.seq, wid));
            return None;
        }
        Some(format!("{id} is read-only: it is a live reading of the host; only {} .cmd can be written", self.shell_eid()))
    }

    /// The shell has ended: every line it still owed is answered with what it said up to its end and its exit code.
    fn reap(&mut self) {
        let Some(shell) = self.shell.as_ref() else { return };
        if shell.alive() { return; }
        // whatever finished before the end is answered as it finished; then the rest of what the pipes held
        let (finished, (_, out, err, rc)) = (shell.finished(), shell.burial());
        for d in finished { self.take_pending(d); }
        let owed: Vec<(i64, String)> = self.pending.drain(..).collect();
        for (n, (seq, wid)) in owed.into_iter().enumerate() {
            // the first owed line was the one running when the shell ended: it gets what was said; the rest never ran
            if n == 0 { self.answer(seq, wid, out.trim_end_matches('\n').to_string(), err.trim_end_matches('\n').to_string(), rc); }
            else { self.answer(seq, wid, String::new(), "the shell ended before this line ran".into(), rc); }
        }
    }

    fn take_pending(&mut self, d: Said) {
        if let Some(i) = self.pending.iter().position(|(s, _)| *s == d.seq) { let (_, wid) = self.pending.remove(i).unwrap(); self.answer(d.seq, wid, d.out, d.err, d.rc); }
    }

    /// A line is answered: the cells will say it (cut to the owner's number when it is long).
    fn answer(&mut self, seq: i64, id: String, out: String, err: String, rc: i64) {
        let (out, err) = (cut_middle(&out, self.cap), cut_middle(&err, self.cap));
        self.last = Some(json!({"id": id, "seq": seq, "out": out, "err": err, "rc": rc}));
    }

    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-os: {what}"); } }

    /// Observe, then write the changes and retire the gone. And publish the shell: what it said since the last turn, and whether it is still running.
    fn sync(&mut self, now: f64) {
        let mut nodes: Vec<Node> = Vec::new();
        for s in self.sources.iter_mut() { s.observe(&self.ns, now, &mut nodes); }
        // the shell: lines that finished since the last turn (only the latest answer is shown: a writer waits for its own id before it sends the next line), and whether it still runs
        let finished = self.shell.as_ref().map(Shell::finished).unwrap_or_default();
        for d in finished { self.take_pending(d); }
        self.reap();
        let alive = self.shell.as_ref().map(Shell::alive).unwrap_or(false);
        let mut n = Node::new(self.shell_eid()).set("alive", alive);
        if let Some(l) = &self.last {
            n = n.set("out", l["out"].clone()).set("err", l["err"].clone()).set("rc", l["rc"].clone()).set("done", l.clone());
        }
        nodes.push(n);
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        for n in &nodes {
            live.insert(n.eid.clone());
            if !changed(self.seen.get(&n.eid), &n.props) { seen.insert(n.eid.clone(), n.props.clone()); continue; }   // only `observed_at` moved (or nothing): keep the cells, publish nothing
            for (name, v) in &n.props {
                if let Err(e) = self.peer.publish(&n.eid, name, v) { self.warn("publish", &format!("cannot publish {}.{name} yet: {e}", n.eid)); }
            }
            seen.insert(n.eid.clone(), n.props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) {
            if let Err(e) = self.peer.retire(&gone) { self.warn("retire", &format!("cannot retire {gone}: {e}")); }
        }
    }
}

/// `s` cut to at most `cap` bytes: its head and its tail, and between them a line saying how much was cut (nothing is cut when it fits).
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

/// Whether a node's SETTLED props (all but `observed_at`) differ from what was last published: only then is it republished, so a node whose only change is the read
/// time keeps its cells (and its revision) and the feed does not churn every turn. A node never published before has changed.
fn changed(prev: Option<&Vec<(String, J)>>, props: &[(String, J)]) -> bool {
    let settled = |ps: &[(String, J)]| -> Vec<(String, J)> { ps.iter().filter(|(k, _)| k != "observed_at").cloned().collect() };
    prev.map_or(true, |p| settled(p) != settled(props))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_moved_read_time_is_not_a_change() {
        let p = |a: i64, t: f64| vec![("a".to_string(), json!(a)), ("source".to_string(), json!("os:fs")), ("observed_at".to_string(), json!(t))];
        let prev = p(1, 1.0);
        assert!(!changed(Some(&prev), &p(1, 2.0)), "only observed_at moved: keep the cells");
        assert!(changed(Some(&prev), &p(2, 2.0)), "a settled value moved: republish");
        assert!(changed(None, &p(1, 2.0)), "a new node is a change");
    }
}
