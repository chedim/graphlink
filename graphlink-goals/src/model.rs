//! The model and the door. A planner turn is one completion whose JSON reply the module applies; a worker turn is a
//! tool loop against the seat door's `/mcp` (entity/pack ops and `run_cliff`), for as long as the model calls tools, whose last text is the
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

pub const WORKER_SYS: &str = "One goal task, not a chat: do it with the tools, then end with ONE line: DONE <receipt> / FAILED <why> / STUCK <what you need> / SPLIT <parts>. No receipt, not done. A process is an entity: entity_write {spec:'os::Process:<key>', prop:'spawn', value:{id, argv:[..], cwd, timeout_s}}, then entity_read props [status, rc, output, errors, refused] wait:30; one Process entity per spawn: never reuse a finished one, retire it and use a NEW key; argv is literal, no sh -c. Still running: STUCK, never a false DONE.";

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
pub struct Turn { id: std::cell::RefCell<String>, round: std::cell::Cell<u32>, /// the last round ended in tool calls the connector's run still holds
    held: std::cell::Cell<bool> }

static TURNS: AtomicU64 = AtomicU64::new(0);

/// The GraphLink tool broker: a worker asks for a Clifflet, the bridge sends it over the link, and the seat
/// writes `result`/`error` on the same node. No HTTP door is involved.
pub struct ToolBroker {
    jobs: Mutex<Vec<Job>>,
    done: Mutex<HashMap<u64, Result<String, String>>>,
    /// the model calls waiting for a connector peer, and their results (the same condvar wakes the callers)
    models: Mutex<Vec<ModelJob>>,
    /// the request nodes of a connector round that ended in tool calls, by turn id: the connector's run holds those calls and ends when its request is retired, so they go when the next round is on the seat (or the last answer comes)
    held: Mutex<HashMap<String, Vec<String>>>,
    model_done: Mutex<HashMap<u64, Result<Reply, String>>>,
    model_cv: Condvar,
    cv: Condvar,
    next: AtomicU64,
}

/// the turn id of a request id `<turn>-<round>`
fn turn_of(rid: &str) -> &str { rid.rsplit_once('-').map_or(rid, |(t, _)| t) }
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

struct Job { id: u64, code: String, query: Option<String>, sent: bool }

impl ToolBroker {
    pub fn new() -> ToolBroker { let seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(1); ToolBroker { jobs: Mutex::new(Vec::new()), done: Mutex::new(HashMap::new()), held: Mutex::new(HashMap::new()), models: Mutex::new(Vec::new()), model_done: Mutex::new(HashMap::new()), model_cv: Condvar::new(), cv: Condvar::new(), next: AtomicU64::new(seed) } }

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
        let mut done = self.model_done.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(r) = done.remove(&id) { return r; }
            done = self.model_cv.wait(done).unwrap_or_else(|e| e.into_inner());
        }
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
                if let Some(held) = self.held.lock().unwrap_or_else(|e| e.into_inner()).remove(turn_of(&j.rid)) {   // the run has its next round: the one before can go
                    let ops: Vec<Op> = held.iter().map(|n| Op::Wr { wid: format!("m{}-h-{n}", j.id), id: n.clone(), prop: "retire".into(), value: J::Bool(true) }).collect();
                    link.send(ops)?;
                }
                continue;
            }
            let said = link.read(&graphlink_core::connector::request_node(&j.rid), "answer")?;
            let outcome: Option<Result<Reply, String>> = match graphlink_core::connector::answer(said.as_ref()) {
                graphlink_core::connector::Answer::Running => None,
                graphlink_core::connector::Answer::Done { text, calls, .. } => Some(Ok(Reply { text: text.trim().to_string(), calls })),
                graphlink_core::connector::Answer::Failed(why) => Some(Err(format!("the connector peer {} failed: {why}", j.ns))),
            };
            if let Some(r) = outcome {
                let wants_tools = matches!(&r, Ok(rep) if !rep.calls.is_empty());
                self.model_done.lock().unwrap_or_else(|e| e.into_inner()).insert(j.id, r);
                self.model_cv.notify_all();
                let mut nodes = j.nodes.clone();
                if wants_tools { self.held.lock().unwrap_or_else(|e| e.into_inner()).entry(turn_of(&j.rid).to_string()).or_default().extend(nodes); finished.push(j.id); continue; }
                if let Some(held) = self.held.lock().unwrap_or_else(|e| e.into_inner()).remove(turn_of(&j.rid)) { nodes.extend(held); }
                let ops: Vec<Op> = nodes.iter().map(|n| Op::Wr { wid: format!("m{}-x-{n}", j.id), id: n.clone(), prop: "retire".into(), value: J::Bool(true) }).collect();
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
                    let wr = Op::Wr { wid: format!("query-{}", j.id), id: eid.clone(), prop: "sql".into(), value: J::String(sql.clone()) };
                    peer.send_ops(vec![sub, wr])?;
                    j.sent = true;
                } else if let Some(rows) = peer.read(&eid, "rows")? {
                    let out = rows.as_str().map(str::to_string).unwrap_or_else(|| rows.to_string());
                    eprintln!("graphlink-goals: query result {:?}", out);
                    peer.send_ops(vec![Op::Wr { wid: format!("query-{}-retire", j.id), id: eid, prop: "retire".into(), value: J::Bool(true) }])?;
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
                    let wr = Op::Wr { wid: format!("tool-{}", j.id), id: eid.clone(), prop: "code".into(), value: J::String(j.code.clone()) };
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
                    peer.send_ops(vec![Op::Wr { wid: format!("tool-{}-retire", j.id), id: eid, prop: "retire".into(), value: J::Bool(true) }])?;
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
    fn turn_id(at: u128) -> String { format!("g{at}-{}", TURNS.fetch_add(1, Ordering::Relaxed)) }
    pub fn turn(&self) -> Turn {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        Turn { id: std::cell::RefCell::new(Self::turn_id(at)), round: std::cell::Cell::new(0), held: std::cell::Cell::new(false) }
    }

    /// One call as a turn of its own.
    pub fn complete(&self, msgs: &[Msg], specs: &[J]) -> Result<Reply, String> { self.complete_in(&self.turn(), msgs, specs) }

    /// One round of `turn`: to the connector peer when there is one, else by curl to the server.
    pub fn complete_in(&self, turn: &Turn, msgs: &[Msg], specs: &[J]) -> Result<Reply, String> {
        let body = build_body(&self.model, msgs, specs, None, self.reasoning.as_ref())?;
        if let Some((ns, broker)) = &self.connector {
            // a round continues the turn only while the run holds tool calls; after a text the run is over, so the next call starts a run of its own (round 1 of a new turn id)
            if turn.round.get() > 0 && !turn.held.get() {
                let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                *turn.id.borrow_mut() = Self::turn_id(at);
                turn.round.set(0);
            }
            turn.round.set(turn.round.get() + 1);
            let r = broker.call_model(ns, &format!("{}-{}", turn.id.borrow(), turn.round.get()), &body);
            turn.held.set(matches!(&r, Ok(rep) if !rep.calls.is_empty()));
            return r;
        }
        let mut run = Run::spawn(&self.curl_bin, &self.url(), self.key.as_deref(), &body.to_string())?;
        let mut stream = Stream::default();
        let mut status: Option<u64> = None;
        let mut closed = 0;
        let mut tail = String::new();
        loop {
            match run.rx.recv() {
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
                Err(_) => { run.term(); return Err("the model call ended without an answer".into()); }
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
        f("entity_read", "Read an entity: no props = its index; props = those values. wait (s) holds while pending.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "array", "items": {"type": "string"}}, "max": {"type": "integer"}, "wait": {"type": "number"}}, "required": ["spec"]})),
        f("entity_write", "Set one property; what reacts runs. wait (s) holds for the receipt; else read <prop>_result.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "prop": {"type": "string"}, "value": {}, "wait": {"type": "number"}}, "required": ["spec", "prop"]})),
        f("pack_write", "Write a pack (name + c1f text). Read the result's state/error; fix it if it did not load.", json!({"type": "object", "properties": {"name": {"type": "string"}, "text": {"type": "string"}}, "required": ["name", "text"]})),
        f("pack_read", "Read a pack's load state and error.", json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]})),
        f("entity_create", "Create an entity (refused if it exists).", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "object"}}, "required": ["spec", "props"]})),
        f("entity_update", "Set several properties; the others stay.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "object"}}, "required": ["spec", "props"]})),
        f("entity_delete", "Remove an entity.", json!({"type": "object", "properties": {"spec": {"type": "string"}}, "required": ["spec"]})),
        f("run_cliff", "Run a c1f block; its last line is the value.", json!({"type": "object", "properties": {"code": {"type": "string"}}, "required": ["code"]})),
    ]
}

/// A call whose arguments were cut or malformed is not run: the model is told what was wrong and sends it again (a long write needs smaller pieces).
pub fn bad_call_note(c: &J) -> Option<String> {
    c["bad"].as_str().map(|b| format!("error: {b}. Send the call again with valid JSON arguments; a large text goes in smaller pieces."))
}

/// One worker turn: a tool loop on the door; the last text (no tool call) is the verdict.
pub fn worker_turn(provider: &Provider, broker: &ToolBroker, prompt: &str) -> Result<String, String> {
    let mut msgs = vec![
        Msg { role: "system".into(), content: WORKER_SYS.to_string(), tool_calls: None },
        Msg { role: "user".into(), content: prompt.to_string(), tool_calls: None },
    ];
    let specs = worker_tools();
    let turn = provider.turn();
    loop {
        let reply = provider.complete_in(&turn, &msgs, &specs)?;
        if reply.calls.is_empty() { return Ok(reply.text); }
        let mut results = Vec::new();
        for c in &reply.calls {
            let name = c["name"].as_str().unwrap_or("");
            let mut result = if let Some(note) = bad_call_note(c) {
                note
            } else if name == "entity_query" {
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
            results.push(result);
        }
        let calls: Vec<J> = reply.calls.iter().map(|c| json!({"function": {"name": c["name"], "arguments": c["arguments"]}})).collect();
        msgs.push(Msg { role: "assistant".into(), content: reply.text, tool_calls: Some(J::Array(calls)) });
        for result in results { msgs.push(Msg { role: "tool".into(), content: result, tool_calls: None }); }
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
    fn a_call_with_bad_arguments_is_answered_with_what_was_wrong_and_is_not_run() {
        let bad = json!({"name": "entity_write", "arguments": {}, "bad": "the arguments of the call to entity_write are not JSON: {\"spec\":"});
        let note = bad_call_note(&bad).expect("a bad call is answered");
        assert!(note.starts_with("error:") && note.contains("not JSON") && note.contains("again"), "{note}");
        assert!(bad_call_note(&json!({"name": "entity_read", "arguments": {"spec": "X:1"}})).is_none(), "a good call is run");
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
    fn a_round_that_ended_in_a_tool_call_keeps_its_request_until_the_next_round_of_the_turn_is_written() {
        // the claude connector ends a run whose request was retired, and its child holds the tool call for the next round (2026-12-17: "no run for the turn ... cannot continue it")
        let broker = std::sync::Arc::new(ToolBroker::new());
        let b1 = broker.clone();
        let t1 = std::thread::spawn(move || b1.call_model("claude", "turn7-1", &json!({"model": "m", "messages": [{"role": "user", "content": "hi"}]})));
        let mut link = Link::default();
        let mut waited = 0;
        while link.sent.is_empty() && waited < 200 { broker.service_models(&mut link).unwrap(); std::thread::sleep(Duration::from_millis(10)); waited += 1; }
        link.answer = Some(json!({"state": "done", "text": "", "finish": "tool_calls", "tool_calls": [{"name": "echo", "arguments": {}}]}));
        broker.service_models(&mut link).unwrap();
        assert!(t1.join().unwrap().is_ok());
        let retired = |l: &Link| l.sent.iter().filter(|o| matches!(o, Op::Wr { prop, .. } if prop == "retire")).count();
        assert_eq!(retired(&link), 0, "round 1 ended in a tool call: its request stays for the run that holds the call");
        let b2 = broker.clone();
        let t2 = std::thread::spawn(move || b2.call_model("claude", "turn7-2", &json!({"model": "m", "messages": [{"role": "user", "content": "hi"}]})));
        let mark = link.sent.len();
        link.answer = Some(json!({"state": "running"}));
        waited = 0;
        while link.sent.len() == mark && waited < 200 { broker.service_models(&mut link).unwrap(); std::thread::sleep(Duration::from_millis(10)); waited += 1; }
        assert!(retired(&link) > 0, "round 2 is on the seat: round 1's request goes");
        link.answer = Some(json!({"state": "done", "text": "noon", "finish": "stop"}));
        broker.service_models(&mut link).unwrap();
        assert_eq!(t2.join().unwrap().unwrap().text, "noon");
    }

    #[test]
    fn a_call_after_a_text_answer_starts_a_new_turn_because_the_run_that_answered_is_over() {
        // the worker asks again after a text with no result line; the claude run that wrote the text has ended, and "round 2" of its turn is "no run for the turn" (2026-12-17)
        let broker = std::sync::Arc::new(ToolBroker::new());
        let provider = std::sync::Arc::new(Provider { curl_bin: "curl".into(), base_url: String::new(), model: "connector".into(), key: None, reasoning: None, connector: Some(("claude".into(), broker.clone())) });
        let p2 = provider.clone();
        let h = std::thread::spawn(move || { let turn = p2.turn(); let msgs = vec![Msg { role: "user".into(), content: "hi".into(), tool_calls: None }]; (p2.complete_in(&turn, &msgs, &[]).map(|r| r.text), p2.complete_in(&turn, &msgs, &[]).map(|r| r.text)) });
        let mut link = Link::default();
        link.answer = Some(json!({"state": "done", "text": "words", "finish": "stop"}));
        let requests = |l: &Link| -> Vec<String> { l.sent.iter().filter_map(|o| if let Op::Wr { id, prop, .. } = o { if prop == "messages" { id.strip_prefix("membrane::LlmRequest:").map(String::from) } else { None } } else { None }).collect() };
        let mut waited = 0;
        while !h.is_finished() && waited < 500 { broker.service_models(&mut link).unwrap(); std::thread::sleep(Duration::from_millis(10)); waited += 1; }
        let (a, b) = h.join().unwrap();
        assert_eq!((a.unwrap(), b.unwrap()), ("words".to_string(), "words".to_string()));
        let rids = requests(&link);
        assert_eq!(rids.len(), 2, "{rids:?}");
        assert!(rids[0].ends_with("-1") && rids[1].ends_with("-1"), "both are round 1 of a run: {rids:?}");
        assert_ne!(rids[0], rids[1], "and two different turns: {rids:?}");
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
