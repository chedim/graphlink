//! The mind's loop (README): a GraphLink peer of the seat that OWNS the React loop -- read the world's AUTHORED changes since the cursor over the link (`Op::Changes` / the seat's
//! `Op::Page` answer), render them as c1f, make ONE bounded model call, write the model's single `<run>` block back through the seat's peer clifflet runner (`membrane::Cliff:<ns>:<id>.code`),
//! advance the cursor. Its state (the cursor, the in-flight call, retries) lives HERE, never in the world's graph -- the "no leak" the c1f pack cannot give.
//! Sans-I/O like the peer: `tick` is called by whoever owns the thread and never blocks.
use crate::http::{Ev, Run, STATUS_MARK};
use crate::peer::Peer;
use crate::wire::{build_body, Msg, Stream};
use graphlink_core::frame::{Op, Target};
use graphlink_core::link::Event;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

/// The prefixes of the seat's graph the mind watches (its SUBSCRIPTIONS, applied as a filter over the feed): a person's messages and the commands.
const SUBS: [&str; 2] = ["membrane::Chat:main:message", "Command:"];
/// The machinery rows dropped from the window: the seat's own churn, not the mind's input.
const DROP: [&str; 9] = ["Cron:", "Pool:", "Fetch:", "Request:", "LlmCall:", "React:", "ReactMark:", "Embed:", "membrane::Embed:"];
/// The beat: the loop polls the feed at least this often (the 0.1 Hz watcher, made per-mind).
const BEAT: Duration = Duration::from_millis(1000);
/// The window bounds (one call carries at most this many rows / characters; the overflow is told).
const MAX_N: usize = 40;
const MAX_C: usize = 8000;
/// How much of curl's stderr, or of a server's error body, an error says.
const TAIL: usize = 2000;
/// The mind's contract.
const SYS: &str = "-- you are the mind, a graph the model programs. BELOW is <window>: what CHANGED in the seat's graph since your last reply, one line per property.\n-- REPLY with ONE block; the tags are LITERAL text:\n<run>\n<your c1f statements, one per line>\n</run>\nA c1f program is one statement per line, no semicolons, no double-quoted strings; a dict key is a quoted text {'k': v}.\n-- An <answer> block (below the window) names the turn.outcome target of each person waiting: write THOSE EXACTLY (copy the words). If you need a command's output first, run it now; its output comes in your NEXT window and the <answer> line is still there -- answer then. Once you write a turn.outcome it is answered: do NOT answer it again.\n-- A person waiting in an <answer> line MUST be answered: never decline or ignore it. If the output you need is not shown yet, reply with a minimal <run> that changes nothing (one harmless write, e.g. ('Note:wait').t = clock) to move one window on -- the <answer> line comes back with the output, answer then.\n-- To do nothing (no person waiting, no action worth taking): reply with NO <run> block.\n-- To RUN A SHELL COMMAND (pwd, ls, git, ...): two lines in the <run> block (one id; the seat's driver runs it, its stdout comes to your NEXT window):\n   ('Command:m1').cmd = 'pwd'\n   ('Command:m1').run = {'id': 'r1'}\n   its stdout is Command:m1 .output next window. To answer a person with it: run now, read it next window, then write the turn.outcome.\n-- You may write any entity. Your own writes are not your trigger.";

#[derive(Clone, Debug)]
pub struct Config {
    /// The namespace this peer owns (the cliff nodes are `membrane::Cliff:<ns>:<id>`); the seat's `peers` fact names it.
    pub ns: String,
    pub curl_bin: String,
    /// The server's base: the call goes to `<base_url>/chat/completions`.
    pub base_url: String,
    pub model: String,
    /// The NAME of the environment variable that holds the API key; `None` is a server that wants none.
    pub key_env: Option<String>,
    /// How long to wait for a curl to be gone after a SIGTERM.
    pub term_wait: Duration,
}

/// The in-flight model call (one at a time).
struct Call {
    run: Run,
    stream: Stream,
    status: Option<u16>,
    body: String,
    tail: String,
    closed: u8,
}

pub struct Handler {
    cfg: Config,
    subscribed: bool,
    /// the seq the next window starts after (the mind's own cursor -- its bookkeeping, never the world's)
    cursor: i64,
    qid: u64,
    /// the qid of the changes request in flight (`None`: none)
    awaiting: Option<String>,
    call: Option<Call>,
    /// the rows of the feed the current call answers (the window)
    rows: Vec<J>,
    /// the feed head the last Page reported (its `total`): the mind jumps its cursor here, so a gap it cannot see (machinery) is not re-read for ever
    head: Option<i64>,
    /// the cp of each person's message seen in the feed and not yet answered (the mind's own state: the message row is a delta and is not re-shown next window)
    pending: Vec<String>,
    /// when the next feed poll is due (the beat)
    next_poll: Instant,
    /// the cliff id counter (unique per turn, so the seat's runner makes one node per run)
    n: u64,
}

impl Handler {
    pub fn new(cfg: Config) -> Handler {
        Handler { cfg, subscribed: false, cursor: 0, head: None, pending: Vec::new(), qid: 0, awaiting: None, call: None, rows: Vec::new(), next_poll: Instant::now(), n: 0 }
    }

    fn key(&self) -> Result<Option<String>, String> {
        let Some(name) = &self.cfg.key_env else { return Ok(None) };
        match std::env::var(name) { Ok(k) if !k.is_empty() => Ok(Some(k)), _ => Err(format!("the environment variable {name}, which holds the API key, is not set in the environment of this peer")) }
    }
    fn mask(&self, text: &str) -> String { match self.key() { Ok(Some(k)) => text.replace(&k, "[key]"), _ => text.to_string() } }

    /// One turn of the mind: take the seat's ops (a `Page` is its feed answer), start a call when the window has something, drain the call, poll the feed on the beat.
    pub fn tick(&mut self, peer: &mut Peer) -> Result<Vec<Event>, String> {
        let events = peer.poll()?;
        let seen = peer.before();
        if !peer.is_open() { return Ok(events); }
        if !self.subscribed { for p in SUBS { peer.subscribe(Target::Prefix(p.into()), None)?; } self.subscribed = true; }
        // the seat's answer to our changes request: the feed rows become the window, and a call begins
        for e in &events {
            if let Event::Op(Op::Page { qid, rows, total, .. }) = e {
                if self.awaiting.as_deref() == Some(qid.as_str()) {
                    self.awaiting = None;
                    self.rows = rows.clone();
                    if let Some(t) = total { self.head = Some(*t as i64); }
                    for r in &self.rows { if let Some(rest) = r["eid"].as_str().and_then(|e| e.strip_prefix("membrane::Chat:")) { if rest.contains(":message:") && !rest.contains(":turn") { let cp = rest.to_string(); if !self.pending.contains(&cp) { self.pending.push(cp); } } } }
                    self.begin()?;
                }
            }
        }
        if self.call.is_some() { self.drain(peer)?; }
        // the beat: ask for the authored feed since the cursor (only when nothing is in flight)
        if self.awaiting.is_none() && self.call.is_none() && Instant::now() >= self.next_poll {
            self.next_poll = Instant::now() + BEAT;
            self.qid += 1;
            let qid = self.qid.to_string();
            peer.send(vec![Op::Changes { qid: qid.clone(), since: self.cursor as f64 }])?;
            self.awaiting = Some(qid);
        }
        if let Err(e) = peer.after(seen) { eprintln!("graphlink-react: reclaiming slots: {e}"); }
        Ok(events)
    }

    /// The window is the feed rendered as c1f. A call is made only when the window holds a FRESH change -- one that is not the mind's own write (the cliff runner's `by`): the mind's own writes (the block it just ran, the outcome it wrote) are SHOWN but never make it call itself.
    fn begin(&mut self) -> Result<(), String> {
        let fresh = self.rows.iter().any(|r| !r["by"].as_str().unwrap_or("").starts_with("cliff"));
        let window = render(&self.rows);
        if window.trim().is_empty() || !fresh { self.advance(); return Ok(()); }
        let ask = if self.pending.is_empty() { String::new() } else { format!("\n<answer>\n{}\n</answer>", self.pending.iter().map(|c| format!("membrane::Chat['{c}']:turn.outcome = {{'text': '<your answer>'}}")).collect::<Vec<_>>().join("\n")) };
        let body = build_body(&self.cfg.model, &[Msg { role: "system".into(), content: SYS.into(), tool_calls: None }, Msg { role: "user".into(), content: format!("<window>\n{window}\n</window>{ask}"), tool_calls: None }], &[], None)?;
        let key = self.key()?;
        let url = format!("{}/chat/completions", self.cfg.base_url.trim_end_matches('/'));
        let run = Run::spawn(&self.cfg.curl_bin, &url, key.as_deref(), &body.to_string())?;
        self.call = Some(Call { run, stream: Stream::default(), status: None, body: String::new(), tail: String::new(), closed: 0 });
        Ok(())
    }

    fn advance(&mut self) { self.cursor = self.head.take().unwrap_or_else(|| head(&self.rows).unwrap_or(self.cursor)); self.rows.clear(); }

    fn drain(&mut self, peer: &mut Peer) -> Result<(), String> {
        loop {
            let Some(c) = self.call.as_mut() else { return Ok(()) };
            let Ok(ev) = c.run.rx.try_recv() else { return Ok(()) };
            match ev {
                Ev::Err(line) => { c.tail.push_str(&line); c.tail.push('\n'); c.tail = tail_of(&c.tail, TAIL); }
                Ev::Out(line) => {
                    if let Some(data) = line.strip_prefix("data:") {
                        if let Ok(grew) = c.stream.feed(data) {
                            if grew && c.stream.done { break; }
                        }
                    } else if let Some(code) = line.strip_prefix(STATUS_MARK) {
                        c.status = code.trim().parse().ok().filter(|s: &u16| *s != 0);
                    } else if !line.is_empty() && c.body.len() < 8 * TAIL {
                        c.body.push_str(&line); c.body.push('\n');
                    }
                }
                Ev::Closed => {
                    c.closed += 1;
                    if c.closed >= 2 { break; }
                }
            }
        }
        let done = self.call.as_ref().map(|c| c.closed >= 2 || c.stream.done).unwrap_or(false);
        if done { self.complete(peer)?; }
        Ok(())
    }

    /// The call is over: the reply's `<run>` block (if any) goes to the seat's peer clifflet runner; the cursor advances past the rows shown.
    fn complete(&mut self, peer: &mut Peer) -> Result<(), String> {
        let c = self.call.take().expect("call");
        if let Some(s) = c.status { if !(200..300).contains(&s) { eprintln!("graphlink-react: {}", self.mask(&http_error(s, &c.body))); } }
        let reply = c.stream.text.clone();
        if let Some(block) = extract_run(&reply) {
            if block.contains("turn.outcome") { self.pending.clear(); }
            self.n += 1;
            let run = format!("{}{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0), self.n);
            peer.send(vec![Op::Wr {
                wid: format!("w{run}"),
                id: format!("membrane::Cliff:{}:{run}", self.cfg.ns),
                prop: "code".into(),
                value: json!(block),
            }])?;
        }
        self.advance();
        Ok(())
    }

    /// The seat's end is gone: a call gets a SIGTERM, and this waits (at most `term_wait`) for the curl to be gone.
    pub fn shutdown(&mut self) {
        if let Some(c) = self.call.take() {
            c.run.term();
            let end = Instant::now() + self.cfg.term_wait;
            let mut run = c.run;
            while Instant::now() < end {
                if let Ok(Some(_)) = run.child.try_wait() { break; }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// The feed rows rendered as c1f: one line per property, the machinery dropped, the NEWEST `MAX_N` kept, the whole capped at `MAX_C`.
fn render(rows: &[J]) -> String {
    let kept: Vec<String> = rows.iter().filter(|r| {
        let eid = r["eid"].as_str().unwrap_or("");
        !eid.is_empty() && SUBS.iter().any(|p| eid.starts_with(p)) && !DROP.iter().any(|p| eid.starts_with(p))
    }).map(|r| format!("-- {}.{} = {}", r["eid"].as_str().unwrap_or(""), r["prop"].as_str().unwrap_or(""), clip(&r["new"].to_string(), 200))).collect();
    let shown = &kept[kept.len().saturating_sub(MAX_N)..];
    let mut out = shown.join("\n");
    if kept.len() > shown.len() { out = format!("{out}\n-- and {} earlier rows, not shown", kept.len() - shown.len()); }
    clip(&out, MAX_C)
}

/// The highest seq in the feed (the next cursor); `None` when there are no rows.
fn head(rows: &[J]) -> Option<i64> { rows.iter().filter_map(|r| r["seq"].as_i64()).max() }

/// The program in a reply: the `<run>` block when it is tagged, else the whole reply when it looks like a c1f write (the model wrote the program bare). `None` when there is nothing to run (an empty reply, or prose: the mind chose to do nothing).
fn extract_run(reply: &str) -> Option<String> {
    let r = reply.trim();
    if let Some(open) = r.find("<run>") {
        let rest = &r[open + "<run>".len()..];
        if let Some(close) = rest.find("</run>") { let b = rest[..close].trim(); if !b.is_empty() { return Some(b.to_string()); } }
    }
    let low = r.to_lowercase();
    if r.contains(" = ") && !low.starts_with("no ") && !low.starts_with("i ") && !low.starts_with("the ") && !low.starts_with("nothing") { return Some(r.to_string()); }
    None
}

/// The first `n` bytes of `s`, on a character boundary.
fn clip(s: &str, n: usize) -> String {
    if s.len() <= n { return s.to_string(); }
    let mut end = n;
    while !s.is_char_boundary(end) { end -= 1; }
    s[..end].to_string()
}

/// The end of `s`, at most `n` bytes, on a character boundary.
fn tail_of(s: &str, n: usize) -> String {
    if s.len() <= n { return s.to_string(); }
    let mut from = s.len() - n;
    while !s.is_char_boundary(from) { from += 1; }
    s[from..].to_string()
}

/// What a server's error body says: its `error.message` when it is the usual JSON, else the body itself (the end of it).
fn http_error(status: u16, body: &str) -> String {
    let said = serde_json::from_str::<J>(body.trim()).ok().and_then(|v| v["error"]["message"].as_str().map(String::from)).unwrap_or_else(|| body.trim().to_string());
    format!("the server answered HTTP {status}{}", if said.is_empty() { String::new() } else { format!(": {}", tail_of(&said, TAIL)) })
}
