//! The model and the door. A planner turn is one completion whose JSON reply the module applies; a worker turn is a
//! tool loop against the seat door's `/mcp` (entity/pack ops and `run_cliff`), up to `max_rounds`, whose last text is the
//! task's verdict. Both run inside the peer, on the OpenAI-compatible endpoint the owner names.
use crate::dsml;
use crate::http::{Ev, Run, STATUS_MARK};
use crate::peer::Peer;
use crate::wire::{build_body, Msg, Stream};
use graphlink_core::frame::{Op, Target};
use serde_json::{json, Value as J};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const WORKER_SYS: &str = "-- This is ONE goal WORKER turn (a task of a Goal), not a chat: do the task with the tools, to the end of this turn; several tool calls are fine. Do not plan other work and do not speak to the chat. There is no shell: the Process port is an ENTITY: entity_write {spec:'os::Process:<key>', prop:'spawn', value:{'id':'<new>','argv':['<program>','<arg>',...],'cwd':...,'timeout_s':...}}, then entity_read {spec:'os::Process:<key>', props:['status','running','rc','output','errors'], wait:30}; NEVER call os::Process(...) in run_cliff and never use sh -c/bash -lc (argv is literal). If a process is still running, end STUCK (a later task/read collects it), never a false DONE. Finish with ONE line: DONE <the receipt that proves it> / FAILED <what went wrong> / STUCK <what you need: a decision or other work> / SPLIT <the parts it needs>. A DONE without a receipt is not done.";

pub struct Provider {
    pub curl_bin: String,
    pub base_url: String,
    pub model: String,
    pub key: Option<String>,
    pub reasoning: Option<J>,
    /// A connector peer (graphlink-claude, -anthropic, -openai): its namespace and the broker that carries the requests over the link. With it every call goes to the connector as nodes, not to
    /// `base_url` by curl (`--connector-ns`).
    pub connector: Option<(String, std::sync::Arc<ToolBroker>)>,
}

/// One turn of a model: its id and the round the next call is. A connector keeps one child per turn and hands a round's tool results to it, so a request is `<turn>-<round>`.
pub struct Turn { id: String, round: std::cell::Cell<u32> }

static TURNS: AtomicU64 = AtomicU64::new(0);

/// The GraphLink tool broker: a worker asks for a Clifflet, the bridge sends it over the link, and the seat
/// writes `result`/`error` on the same node. No HTTP door is involved.
pub struct ToolBroker {
    jobs: Mutex<Vec<Job>>,
    done: Mutex<HashMap<u64, Result<String, String>>>,
    /// the model calls waiting for a connector peer, and their results (the same condvar wakes the callers)
    models: Mutex<Vec<ModelJob>>,
    model_done: Mutex<HashMap<u64, Result<Reply, String>>>,
    model_cv: Condvar,
    cv: Condvar,
    next: AtomicU64,
}

struct ModelJob { id: u64, rid: String, ns: String, body: J, sent: bool, nodes: Vec<String> }

/// What a model call needs of the link: send ops, read a value the seat published. `Peer` is one; a test is another.
pub trait ModelLink {
    fn send(&mut self, ops: Vec<Op>) -> Result<(), String>;
    fn read(&self, eid: &str, prop: &str) -> Result<Option<J>, String>;
}
impl ModelLink for Peer {
    fn send(&mut self, ops: Vec<Op>) -> Result<(), String> { self.send_ops(ops) }
    fn read(&self, eid: &str, prop: &str) -> Result<Option<J>, String> { Peer::read(self, eid, prop) }
}

/// How long a connector may take to answer a round (curl's own bound is 300 s).
const CONNECTOR_WAIT: Duration = Duration::from_secs(330);

struct Job { id: u64, code: String, query: Option<String>, sent: bool }

impl ToolBroker {
    pub fn new() -> ToolBroker { let seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(1); ToolBroker { jobs: Mutex::new(Vec::new()), done: Mutex::new(HashMap::new()), models: Mutex::new(Vec::new()), model_done: Mutex::new(HashMap::new()), model_cv: Condvar::new(), cv: Condvar::new(), next: AtomicU64::new(seed) } }

    /// Run one Clifflet over GraphLink and wait for its `result` (the seat's Clifflet runner).
    pub fn call(&self, code: &str) -> Result<String, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).push(Job { id, code: code.to_string(), query: None, sent: false });
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(r) = done.remove(&id) { return r; }
            let left = deadline.checked_duration_since(Instant::now());
            if left.is_none() { break; }
            let (g, _) = self.cv.wait_timeout(done, left.unwrap()).unwrap_or_else(|e| e.into_inner());
            done = g;
        }
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).retain(|j| j.id != id);
        Err("goal tool call timed out (the seat returned no Clifflet result; the link is the only channel)".to_string())
    }

    /// entity_query: write the SQL to a Query node and read its getter `rows` over GraphLink.
    pub fn call_query(&self, sql: &str) -> Result<String, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).push(Job { id, code: String::new(), query: Some(sql.to_string()), sent: false });
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(r) = done.remove(&id) { return r; }
            let left = deadline.checked_duration_since(Instant::now());
            if left.is_none() { break; }
            let (g, _) = self.cv.wait_timeout(done, left.unwrap()).unwrap_or_else(|e| e.into_inner());
            done = g;
        }
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).retain(|j| j.id != id);
        Err("entity_query timed out (the seat did not return Query.rows over GraphLink)".to_string())
    }


    /// One model call, to a connector peer: the request nodes are written over the link by the bridge (`service`), and this waits for the connector's answer (`<turn>-<round>` is `rid`).
    pub fn call_model(&self, ns: &str, rid: &str, body: &J) -> Result<Reply, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.models.lock().unwrap_or_else(|e| e.into_inner()).push(ModelJob { id, rid: rid.to_string(), ns: ns.to_string(), body: body.clone(), sent: false, nodes: Vec::new() });
        let deadline = Instant::now() + CONNECTOR_WAIT;
        let mut done = self.model_done.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(r) = done.remove(&id) { return r; }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else { break };
            let (g, _) = self.model_cv.wait_timeout(done, left).unwrap_or_else(|e| e.into_inner());
            done = g;
        }
        self.models.lock().unwrap_or_else(|e| e.into_inner()).retain(|j| j.id != id);
        Err(format!("the connector peer did not answer in {} s", CONNECTOR_WAIT.as_secs()))
    }

    /// One bridge turn for the model calls: write the request of a call not sent yet (the subscription to its `answer` first, then the message and tool nodes, then the request: one frame
    /// each, in that order), and take the answers that are whole (the request's nodes are retired with the answer, so their slots come back).
    pub fn service_models(&self, link: &mut dyn ModelLink) -> Result<(), String> {
        let mut jobs = self.models.lock().unwrap_or_else(|e| e.into_inner());
        let mut finished: Vec<u64> = Vec::new();
        for j in jobs.iter_mut() {
            if !j.sent {
                let (pre, trigger) = graphlink_core::connector::request_writes(&j.rid, &j.ns, &j.body);
                j.nodes = graphlink_core::connector::request_nodes(&pre, &trigger);
                let wr = |ws: Vec<graphlink_core::connector::Write>, tag: &str| -> Vec<Op> { ws.into_iter().enumerate().map(|(i, (id, prop, value))| Op::Wr { wid: format!("m{}-{tag}{i}", j.id), id, prop, value }).collect() };
                link.send(vec![Op::Sub { target: Target::Id(graphlink_core::connector::request_node(&j.rid)), props: Some(vec!["answer".to_string()]), limit: None }])?;
                link.send(wr(pre, "p"))?;
                link.send(wr(trigger, "t"))?;
                j.sent = true;
                continue;
            }
            let said = link.read(&graphlink_core::connector::request_node(&j.rid), "answer")?;
            let outcome: Option<Result<Reply, String>> = match graphlink_core::connector::answer(said.as_ref()) {
                graphlink_core::connector::Answer::Running => None,
                graphlink_core::connector::Answer::Done { text, calls, .. } => Some(Ok(Reply { text: text.trim().to_string(), calls })),
                graphlink_core::connector::Answer::Failed(why) => Some(Err(format!("the connector peer {} failed: {why}", j.ns))),
            };
            if let Some(r) = outcome {
                self.model_done.lock().unwrap_or_else(|e| e.into_inner()).insert(j.id, r);
                self.model_cv.notify_all();
                let ops: Vec<Op> = j.nodes.iter().map(|n| Op::Wr { wid: format!("m{}-x-{n}", j.id), id: n.clone(), prop: "retire".into(), value: J::Bool(true) }).collect();
                link.send(ops)?;
                finished.push(j.id);
            }
        }
        jobs.retain(|j| !finished.contains(&j.id));
        Ok(())
    }

    /// One bridge turn: send waiting Clifflets and take the results the seat wrote.
    pub fn service(&self, peer: &mut Peer) -> Result<(), String> {
        self.service_models(peer)?;
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let mut finished: Vec<u64> = vec![];
        for j in jobs.iter_mut() {
            if let Some(sql) = &j.query {
                let eid = format!("membrane::Query:goals:{}", j.id);
                if !j.sent {
                    eprintln!("graphlink-goals: query sql {:?}", sql);
                    let sub = Op::Sub { target: Target::Id(eid.clone()), props: Some(vec!["rows".to_string()]), limit: None };
                    let wr = Op::Wr { wid: format!("query-{}", j.id), id: eid, prop: "sql".into(), value: J::String(sql.clone()) };
                    peer.send_ops(vec![sub, wr])?;
                    j.sent = true;
                } else if let Some(rows) = peer.read(&eid, "rows")? {
                    let out = rows.as_str().map(str::to_string).unwrap_or_else(|| rows.to_string());
                    eprintln!("graphlink-goals: query result {:?}", out);
                    self.done.lock().unwrap_or_else(|e| e.into_inner()).insert(j.id, Ok(out));
                    self.cv.notify_all();
                    finished.push(j.id);
                }
            } else {
                let eid = format!("membrane::Cliff:goals:{}", j.id);
                if !j.sent {
                    eprintln!("graphlink-goals: tool code {:?}", j.code);
                    let sub = Op::Sub { target: Target::Id(eid.clone()), props: Some(vec!["finished".to_string(), "result".to_string(), "error".to_string()]), limit: None };
                    let quiet = Op::Wr { wid: format!("tool-{}-q", j.id), id: eid.clone(), prop: "quiet".into(), value: J::Bool(true) };
                    let wr = Op::Wr { wid: format!("tool-{}", j.id), id: eid, prop: "code".into(), value: J::String(j.code.clone()) };
                    peer.send_ops(vec![sub, quiet, wr])?;
                    j.sent = true;
                } else if peer.read(&eid, "finished")?.and_then(|v| v.as_bool()) == Some(true) {
                    let err = peer.read(&eid, "error")?;
                    let res = peer.read(&eid, "result")?;
                    let out: Result<String, String> = if let Some(e) = err {
                        if e.is_null() { Ok(res.map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_else(|| "null".into())) }
                        else { Err(e.to_string()) }
                    } else { Ok(res.map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_else(|| "null".into())) };
                    eprintln!("graphlink-goals: tool result {:?}", out);
                    self.done.lock().unwrap_or_else(|e| e.into_inner()).insert(j.id, out);
                    self.cv.notify_all();
                    finished.push(j.id);
                }
            }
        }
        jobs.retain(|j| !finished.contains(&j.id));
        Ok(())
    }
}

pub struct Reply { pub text: String, pub calls: Vec<J> }

impl Provider {
    fn url(&self) -> String { format!("{}/chat/completions", self.base_url.trim_end_matches('/')) }

    /// A new turn (a worker turn's whole tool loop, or one planner call).
    pub fn turn(&self) -> Turn {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        Turn { id: format!("g{at}-{}", TURNS.fetch_add(1, Ordering::Relaxed)), round: std::cell::Cell::new(0) }
    }

    /// One call as a turn of its own.
    pub fn complete(&self, msgs: &[Msg], specs: &[J]) -> Result<Reply, String> { self.complete_in(&self.turn(), msgs, specs) }

    /// One round of `turn`: to the connector peer when there is one, else by curl to the server.
    pub fn complete_in(&self, turn: &Turn, msgs: &[Msg], specs: &[J]) -> Result<Reply, String> {
        let body = build_body(&self.model, msgs, specs, None, self.reasoning.as_ref())?;
        if let Some((ns, broker)) = &self.connector {
            turn.round.set(turn.round.get() + 1);
            return broker.call_model(ns, &format!("{}-{}", turn.id, turn.round.get()), &body);
        }
        let mut run = Run::spawn(&self.curl_bin, &self.url(), self.key.as_deref(), &body.to_string())?;
        let mut stream = Stream::default();
        let mut status: Option<u64> = None;
        let mut closed = 0;
        let mut tail = String::new();
        loop {
            match run.rx.recv_timeout(Duration::from_secs(320)) {
                Ok(Ev::Out(line)) => {
                    if let Some(data) = line.strip_prefix("data:") {
                        if stream.feed(data)? && stream.done { break; }
                    } else if let Some(code) = line.strip_prefix(STATUS_MARK) {
                        status = code.trim().parse().ok().filter(|c| *c != 0);
                    } else if !line.is_empty() && tail.len() < 4000 {
                        tail.push_str(&line); tail.push('\n');
                    }
                }
                Ok(Ev::Err(line)) => { if !line.trim().is_empty() { tail.push_str(&line); tail.push('\n'); } }
                Ok(Ev::Closed) => { closed += 1; if closed >= 2 { break; } }
                Err(_) => { run.term(); return Err("the model call timed out".into()); }
            }
        }
        let _ = run.child.wait();
        if let Some(c) = status { if c >= 400 { return Err(format!("the model endpoint answered HTTP {c}: {}", tail.chars().take(400).collect::<String>())); } }
        let (text, mut calls) = dsml::take(&stream.text);
        calls.extend(stream.calls()?);
        Ok(Reply { text: text.trim().to_string(), calls })
    }
}


pub fn worker_tools() -> Vec<J> {
    let f = |name: &str, desc: &str, params: J| json!({"type": "function", "function": {"name": name, "description": desc, "parameters": params}});
    vec![
        f("entity_query", "List entities. q: kind:<Class>, kind!:<Class>, name~:<eid prefix>, last text~:<words> (joined with &); or a Cypher-shaped match. k = rows (default 20, max 100), offset = skip, count = only the number.", json!({"type": "object", "properties": {"q": {"type": "string"}, "k": {"type": "integer"}, "offset": {"type": "integer"}, "count": {"type": "boolean"}}})),
        f("entity_read", "Read an entity: no props = its index (class, properties, getters, setters); props = those values, one line each. wait (s) holds while a value is pending.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "array", "items": {"type": "string"}}, "max": {"type": "integer"}, "wait": {"type": "number"}}, "required": ["spec"]})),
        f("entity_write", "Set one property of an entity; what reacts runs (pack setters, or a port verb: Process spawn, File write, Fetch request, Sql run). wait (s) holds for the receipt; else read <prop>_result.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "prop": {"type": "string"}, "value": {}, "wait": {"type": "number"}}, "required": ["spec", "prop"]})),
        f("pack_write", "Write a pack: name + its c1f text (getters/setters = your lasting memory). Read the result's state/error; fix it if it did not load.", json!({"type": "object", "properties": {"name": {"type": "string"}, "text": {"type": "string"}}, "required": ["name", "text"]})),
        f("pack_read", "Read a pack's load state and error.", json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]})),
        f("entity_create", "Create an entity: spec + its properties (refused when it exists).", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "object"}}, "required": ["spec", "props"]})),
        f("entity_update", "Set several properties of an existing entity; the others stay.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "object"}}, "required": ["spec", "props"]})),
        f("entity_delete", "Remove an entity.", json!({"type": "object", "properties": {"spec": {"type": "string"}}, "required": ["spec"]})),
        f("run_cliff", "Run a c1f block: its last line is the value (or its writes).", json!({"type": "object", "properties": {"code": {"type": "string"}}, "required": ["code"]})),
    ]
}

pub const MAX_TOOL_ROUNDS: u32 = 8;

/// THE PROMPT STAYS SMALL (operator 2026-12-15: "make prompts as small as possible"; a worker request had grown to 48,873 tokens against a 32,768 window): a tool result is kept whole up to `RESULT_CLIP` (the link's value cap, 65,536: nothing larger is ever sent, so in
/// practice a result is never cut; a cap of 1,500 cut a pack's text, the worker read it again and again and never finished, Memo 2026-12-15), and the
/// results of the rounds before the last are cut to `OLD_CLIP` (the model has acted on them; what it still needs it reads again, whole). `OLD_CLIP` is tried, not decided.
pub const RESULT_CLIP: usize = 65_536;
pub const OLD_CLIP: usize = 160;

/// `s` cut to `n` characters (on a character boundary), with a note of how much was cut.
pub fn clip(s: &str, n: usize) -> String {
    let total = s.chars().count();
    if total <= n { return s.to_string(); }
    let head: String = s.chars().take(n).collect();
    format!("{head}\n[... {} more chars cut: read less (fewer props, a narrower query)]", total - n)
}

/// The tool results before index `keep_from` (the earlier rounds') shrink to `OLD_CLIP` characters; every other message stays as it is.
pub fn shrink_old_results(msgs: &mut [Msg], keep_from: usize) {
    for m in msgs.iter_mut().take(keep_from) {
        if m.role == "tool" { m.content = clip(&m.content, OLD_CLIP); }
    }
}

/// One worker turn: a tool loop on the door; the last text (no tool call) is the verdict.
pub fn worker_turn(provider: &Provider, broker: &ToolBroker, prompt: &str, max_rounds: u32) -> Result<String, String> {
    let mut msgs = vec![
        Msg { role: "system".into(), content: WORKER_SYS.to_string(), tool_calls: None },
        Msg { role: "user".into(), content: prompt.to_string(), tool_calls: None },
    ];
    let specs = worker_tools();
    let turn = provider.turn();
    for _ in 0..max_rounds.max(1) {
        let reply = provider.complete_in(&turn, &msgs, &specs)?;
        if reply.calls.is_empty() { return Ok(reply.text); }
        let mut results = Vec::new();
        for c in &reply.calls {
            let name = c["name"].as_str().unwrap_or("");
            let mut result = if name == "entity_query" {
                crate::toolcode::query_sql(&c["arguments"]).map(|sql| broker.call_query(&sql)).unwrap_or_else(|e| Err(e)).unwrap_or_else(|e| format!("error: {e}"))
            } else {
                crate::toolcode::code(name, &c["arguments"]).map(|code| broker.call(&code)).unwrap_or_else(|e| Err(e)).unwrap_or_else(|e| format!("error: {e}"))
            };
            // A foreign read is pending for one pulse while its subscription goes out. Poll here, without a door.
            if name == "entity_read" {
                let mut tries = 0;
                while result.contains("pending") && tries < 12 {
                    std::thread::sleep(Duration::from_millis(250));
                    if let Ok(code) = crate::toolcode::code(name, &c["arguments"]) { result = broker.call(&code).unwrap_or_else(|e| format!("error: {e}")); }
                    tries += 1;
                }
            }
            results.push(clip(&result, RESULT_CLIP));
        }
        let calls: Vec<J> = reply.calls.iter().map(|c| json!({"function": {"name": c["name"], "arguments": c["arguments"]}})).collect();
        msgs.push(Msg { role: "assistant".into(), content: reply.text, tool_calls: Some(J::Array(calls)) });
        let last_batch = msgs.len();
        for result in results { msgs.push(Msg { role: "tool".into(), content: result, tool_calls: None }); }
        shrink_old_results(&mut msgs, last_batch);
    }
    msgs.push(Msg { role: "user".into(), content: "Stop calling tools. Finish with ONE line: DONE <the receipt that proves it> / FAILED <what went wrong> / STUCK <what you need: a decision or other work> / SPLIT <the parts it needs>.".into(), tool_calls: None });
    match provider.complete_in(&turn, &msgs, &[]) {
        Ok(reply) if !reply.text.trim().is_empty() => Ok(reply.text),
        Ok(_) => Ok("STUCK the worker ended without a verdict".into()),
        Err(e) => Ok(format!("STUCK the worker could not finish: {e}")),
    }
}

pub struct PlannerReply {
    pub plan: Option<J>,
    pub decisions: Option<J>,
    pub escalate: Option<J>,
    pub verdict: String,
}

/// One planner turn: one completion; a JSON reply may carry the plan, planner decision answers, escalations and the
/// verdict. The module applies each part.
pub fn planner_turn(provider: &Provider, prompt: &str) -> Result<PlannerReply, String> {
    let msgs = vec![
        Msg { role: "system".into(), content: "You are a goal planner. Reply with ONE JSON object and nothing else.".into(), tool_calls: None },
        Msg { role: "user".into(), content: prompt.to_string(), tool_calls: None },
    ];
    let reply = provider.complete(&msgs, &[])?;
    let Some(v) = json_in(&reply.text) else { return Ok(PlannerReply { plan: None, decisions: None, escalate: None, verdict: reply.text }) };
    let plan = v.get("plan").filter(|p| !p.is_null()).cloned();
    let decisions = v.get("decisions").filter(|p| !p.is_null()).cloned();
    let escalate = v.get("escalate").filter(|p| !p.is_null()).cloned();
    let verdict = v.get("verdict").and_then(J::as_str).map(str::to_string).unwrap_or_else(|| "UNCHANGED no verdict".into());
    Ok(PlannerReply { plan, decisions, escalate, verdict })
}

/// The first JSON object in a reply (a model may wrap it in a code fence or a sentence).
pub fn json_in(text: &str) -> Option<J> {
    let t = text.trim().trim_start_matches("```json").trim_start_matches("```").trim().trim_end_matches("```").trim();
    if let Ok(v) = serde_json::from_str::<J>(t) { return Some(v); }
    let start = t.find('{')?;
    let end = t.rfind('}')?;
    serde_json::from_str::<J>(&t[start..=end]).ok()
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_pack_sized_result_comes_through_whole() {
        // the worker read a pack's text (several thousand characters) and got it cut, read it again and again, and never finished (Memo, 2026-12-15): what the link can carry arrives whole
        let pack = "MemoCore.line getter: 'a line of a pack'\n".repeat(400);                  // about 16,000 characters
        assert!(pack.chars().count() > 15_000);
        assert_eq!(clip(&pack, RESULT_CLIP), pack, "not cut");
        assert!(RESULT_CLIP >= 65_536, "the cap is the link's value cap: nothing larger is ever sent");
    }

    #[test]
    fn a_tool_result_is_clipped_and_says_how_much_was_cut() {
        let long = "é".repeat(RESULT_CLIP + 500);
        let c = clip(&long, RESULT_CLIP);
        assert!(c.chars().count() < RESULT_CLIP + 120, "the clip is the cap plus one short note");
        assert!(c.starts_with(&"é".repeat(RESULT_CLIP)), "the head is kept whole, on a character boundary");
        assert!(c.contains("500 more chars"), "{c}");
        assert_eq!(clip("short", RESULT_CLIP), "short", "a short result is untouched");
    }

    #[test]
    fn the_results_of_earlier_rounds_shrink_to_a_stub_but_the_last_batch_stays() {
        let m = |role: &str, c: &str| Msg { role: role.into(), content: c.to_string(), tool_calls: None };
        let big = "x".repeat(1000);
        let mut msgs = vec![m("system", &big), m("user", &big), m("assistant", ""), m("tool", &big), m("tool", &big), m("assistant", ""), m("tool", &big)];
        shrink_old_results(&mut msgs, 6);
        assert_eq!(msgs[0].content.len(), 1000, "the system and user messages are never touched");
        assert_eq!(msgs[1].content.len(), 1000);
        assert!(msgs[3].content.len() < 300 && msgs[4].content.len() < 300, "an earlier round's results are a stub");
        assert_eq!(msgs[6].content.len(), 1000, "the last batch is whole: the model is reading it now");
    }
    use super::*;

    /// A seat that is not there: it takes what the bridge sends and answers a request's `answer` when told to.
    #[derive(Default)]
    struct Link { sent: Vec<Op>, answer: Option<J> }
    impl ModelLink for Link {
        fn send(&mut self, ops: Vec<Op>) -> Result<(), String> { self.sent.extend(ops); Ok(()) }
        fn read(&self, _eid: &str, prop: &str) -> Result<Option<J>, String> { assert_eq!(prop, "answer"); Ok(self.answer.clone()) }
    }

    #[test]
    fn a_model_call_is_sent_to_the_connector_as_nodes_and_answered_from_the_requests_answer() {
        let broker = std::sync::Arc::new(ToolBroker::new());
        let provider = Provider { curl_bin: "curl".into(), base_url: String::new(), model: "connector".into(), key: None, reasoning: None, connector: Some(("claude".into(), broker.clone())) };
        let b = broker.clone();
        let t = std::thread::spawn(move || {
            let msgs = vec![Msg { role: "user".into(), content: "hi".into(), tool_calls: None }];
            provider.complete(&msgs, &[]).map(|r| (r.text, r.calls.len()))
        });
        let mut link = Link::default();
        let mut waited = 0;
        while link.sent.is_empty() && waited < 200 { b.service_models(&mut link).unwrap(); std::thread::sleep(Duration::from_millis(10)); waited += 1; }
        let wrote = |id: &str, prop: &str| link.sent.iter().any(|o| matches!(o, Op::Wr { id: i, prop: p, .. } if i.contains(id) && p == prop));
        assert!(wrote("membrane::LlmMsg:", "content") && wrote("membrane::LlmRequest:", "server") && wrote("membrane::LlmRequest:", "messages"), "the nodes of the request are written");
        assert!(matches!(link.sent.first(), Some(Op::Sub { .. })), "the answer is subscribed before the request is written");
        let last = link.sent.iter().rposition(|o| matches!(o, Op::Wr { prop, .. } if prop == "messages")).unwrap();
        assert!(link.sent[..last].iter().any(|o| matches!(o, Op::Wr { id, .. } if id.contains("LlmMsg"))), "the messages are before the request that names them");
        link.answer = Some(json!({"state": "running"}));
        b.service_models(&mut link).unwrap();
        link.answer = Some(json!({"state": "done", "text": " pong ", "finish": "stop"}));
        b.service_models(&mut link).unwrap();
        assert_eq!(t.join().unwrap().unwrap(), ("pong".to_string(), 0));
        assert!(link.sent.iter().any(|o| matches!(o, Op::Wr { prop, value, .. } if prop == "retire" && *value == J::Bool(true))), "the request's nodes are retired with the answer");
    }

    #[test]
    fn a_failed_connector_is_a_failed_call_with_its_words() {
        let broker = std::sync::Arc::new(ToolBroker::new());
        let provider = Provider { curl_bin: "curl".into(), base_url: String::new(), model: "connector".into(), key: None, reasoning: None, connector: Some(("claude".into(), broker.clone())) };
        let b = broker.clone();
        let t = std::thread::spawn(move || provider.complete(&[Msg { role: "user".into(), content: "hi".into(), tool_calls: None }], &[]).map(|r| r.text));
        let mut link = Link::default();
        let mut waited = 0;
        while link.sent.is_empty() && waited < 200 { b.service_models(&mut link).unwrap(); std::thread::sleep(Duration::from_millis(10)); waited += 1; }
        link.answer = Some(json!({"state": "error", "error": "claude is not logged in"}));
        b.service_models(&mut link).unwrap();
        let e = t.join().unwrap().unwrap_err();
        assert!(e.contains("claude is not logged in"), "{e}");
    }

    #[test]
    fn the_rounds_of_one_turn_share_its_id_and_count_up() {
        let broker = std::sync::Arc::new(ToolBroker::new());
        let provider = Provider { curl_bin: "curl".into(), base_url: String::new(), model: "connector".into(), key: None, reasoning: None, connector: Some(("claude".into(), broker)) };
        let a = provider.turn();
        let b = provider.turn();
        assert_ne!(a.id, b.id);
        a.round.set(a.round.get() + 1);
        assert_eq!(a.round.get(), 1);
        assert_eq!(b.round.get(), 0);
    }

    #[test]
    fn a_plan_is_read_out_of_a_fenced_reply() {
        let v = json_in("here it is\n```json\n{\"plan\": {\"tasks\": []}, \"verdict\": \"PLANNED nothing\"}\n```").unwrap();
        assert_eq!(v["verdict"], "PLANNED nothing");
    }

    #[test]
    fn plain_text_has_no_plan() {
        assert!(json_in("UNCHANGED nothing to do").is_none());
    }
}
