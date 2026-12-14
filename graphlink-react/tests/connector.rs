//! A model call goes to a CONNECTOR PEER (`--connector-ns`, graphlink-claude / -anthropic / -openai) as nodes, not to a server by curl: a person's message is answered by the connector's
//! `Reply`/`Chunk` nodes. The fake seat here plays both the seat and the connector: it sees the request nodes the reactor writes, answers on `claude::Reply:<rid>` like the peer does, and the test
//! checks that the reactor (1) subscribed to the connector's answer nodes, (2) wrote the whole request (messages, tool, the request with both lists LAST), (3) turned the answer into the
//! reply it forwards to the seat, (4) retired the request's nodes, and (5) when the answer is a tool call, ran the tool and sent the next ROUND of the same turn (`<turn>-2`).
use graphlink_core::frame::{Op, Target, ValBody};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_react::handler::{Config, Handler};
use graphlink_react::peer::{Numbers, Peer};
use graphlink_shm::v2::V2Params;
use graphlink_shm::{remove_region, Shm};
use serde_json::{json, Map, Value as J};
use std::time::{Duration, Instant};

const NUMBERS: Numbers = Numbers { slots: 256, key_cap: 128, val_cap: 4096, epoch: 1, spins: 1_000_000, depth: 32 };

struct Rig { handler: Handler, peer: Peer, ctl: Shm, seat: Link, writes: Vec<(String, String, J)>, subs: Vec<String>, name: String }

impl Rig {
    fn new(tag: &str) -> Rig {
        let name = format!("{tag}{}", std::process::id() % 100000);
        for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
        let mut seat = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![1, 2], initiator: true });
        ctl.send(&seat.open()).unwrap();
        let params = V2Params { queue_bytes: 65_536, window: 1_000, stall_s: 60.0, reassembly_bytes: 1_000_000 };
        let peer = Peer::attach_with(&name, "mind", &NUMBERS, Some(params)).unwrap();
        // curl is NOT used: a connector is set, so a call that tried to spawn this would fail loudly
        let handler = Handler::new(Config { ns: "mind".into(), curl_bin: "/nonexistent/curl".into(), base_url: "http://127.0.0.1:1".into(), model: "m".into(), key_env: None,
            door_url: None, door_token: None, term_wait: Duration::from_secs(1), reasoning: None, connector_ns: Some("claude".into()) });
        Rig { handler, peer, ctl, seat, writes: Vec::new(), subs: Vec::new(), name }
    }
    /// tick the reactor, then play the seat: answer a `Changes` with an empty page, note what the reactor wrote and subscribed to
    fn step(&mut self, n: usize) {
        for _ in 0..n {
            self.handler.tick(&mut self.peer).unwrap();
            while let Some(f) = self.ctl.recv().unwrap() {
                let (evs, _) = self.seat.receive(f);
                for e in evs {
                    match e {
                        Event::Op(Op::Changes { qid, .. }) => { let f = self.seat.send(vec![Op::Page { qid, rows: vec![], next: None, total: Some(0) }]).unwrap(); self.ctl.send(&f).unwrap(); }
                        Event::Op(Op::Wr { id, prop, value, .. }) => self.writes.push((id, prop, value)),
                        Event::Op(Op::Sub { target: Target::Prefix(p), .. }) => self.subs.push(p),
                        _ => {}
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    /// the connector answers: its own `Reply` node and the `Chunk`s, `state` LAST
    fn connector_says(&mut self, rid: &str, text: Option<&str>, tool_call: Option<J>) {
        let val = |id: String, props: J| Op::Val { id, r: 1.0, rid: None, body: ValBody::Props(props) };
        let mut ops = Vec::new();
        let mut reply = Map::new();
        let mut chunks = 0;
        if let Some(t) = text { ops.push(val(format!("claude::Chunk:{rid}:0"), json!({"text": t}))); chunks = 1; }
        reply.insert("chunks".into(), json!(chunks));
        if let Some(c) = tool_call { reply.insert("tool_calls".into(), json!([c])); reply.insert("finish".into(), json!("tool_calls")); } else { reply.insert("finish".into(), json!("stop")); }
        reply.insert("state".into(), json!("done"));
        ops.push(val(format!("claude::Reply:{rid}"), J::Object(reply)));
        let f = self.seat.send(ops).unwrap(); self.ctl.send(&f).unwrap();
    }
    fn wait_for(&mut self, what: &str, f: &dyn Fn(&Rig) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !f(self) { assert!(Instant::now() < end, "timed out waiting for {what}; writes so far: {:#?}", self.writes.iter().map(|w| format!("{} {}", w.0, w.1)).collect::<Vec<_>>()); self.step(2); }
    }
    fn request(&self, round: u32) -> Option<String> {
        self.writes.iter().find(|w| w.0.starts_with("membrane::LlmRequest:") && w.1 == "messages" && w.0.ends_with(&format!("-{round}"))).map(|w| w.0.trim_start_matches("membrane::LlmRequest:").to_string())
    }
}
impl Drop for Rig { fn drop(&mut self) { self.handler.shutdown(); for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{}-{r}", self.name)); } } }

fn person(rig: &mut Rig, seq: f64, eid: &str, text: &str) {
    let f = rig.seat.send(vec![Op::Signal { seq, eid: "Vm:mind".into(), cls: "Vm".into(), prop: "unprocessed".into(),
        value: json!({"eid": eid, "text": text, "sent_by": "person", "at": 100.0}), by: "host:door".into() }]).unwrap();
    rig.ctl.send(&f).unwrap();
}

#[test]
fn a_message_is_answered_by_the_connector_through_nodes_and_not_curl() {
    let mut rig = Rig::new("cn1");
    rig.step(20);
    assert!(rig.subs.iter().any(|p| p == "claude::Reply:") && rig.subs.iter().any(|p| p == "claude::Chunk:"), "the connector's answer nodes are subscribed: {:?}", rig.subs);
    person(&mut rig, 1.0, "membrane::Chat:main:message:m1", "hello there");
    rig.wait_for("the request", &|r| r.request(1).is_some());
    let rid = rig.request(1).unwrap();
    assert!(rid.ends_with("-1"), "round 1 of the turn: {rid}");
    // the whole request: the person's words are in a message node, written BEFORE the request that lists it
    let at = |eid: &str, prop: &str| rig.writes.iter().position(|w| w.0 == eid && w.1 == prop);
    let msgs: Vec<String> = rig.writes.iter().find(|w| w.0 == format!("membrane::LlmRequest:{rid}") && w.1 == "messages").unwrap().2.as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert!(msgs.len() >= 2, "a system and a user message: {msgs:?}");
    let user = msgs.iter().find(|m| rig.writes.iter().any(|w| &w.0 == *m && w.1 == "content" && w.2.as_str().map(|t| t.contains("hello there")).unwrap_or(false))).expect("the person's message is in a node");
    assert!(at(user, "content").unwrap() < at(&format!("membrane::LlmRequest:{rid}"), "messages").unwrap(), "the request is written LAST");
    // the connector answers; the reactor forwards the text as the reply (a program the seat runs)
    rig.connector_says(&rid, Some("hi from claude"), None);
    rig.wait_for("the reply", &|r| r.writes.iter().any(|w| w.0.starts_with("membrane::Cliff:mind:") && w.1 == "code" && w.2.as_str().map(|c| c.contains("hi from claude")).unwrap_or(false)));
    // its request nodes are retired with the answer, so their slots come back
    rig.wait_for("the retire of the request", &|r| r.writes.iter().any(|w| w.0 == format!("membrane::LlmRequest:{rid}") && w.1 == "retire"));
    assert!(rig.writes.iter().any(|w| &w.0 == user && w.1 == "retire"), "and its messages");
}

#[test]
fn a_tool_call_is_run_and_the_next_round_of_the_same_turn_is_sent() {
    let mut rig = Rig::new("cn2");
    rig.step(20);
    person(&mut rig, 1.0, "membrane::Chat:main:message:m1", "what time is it");
    rig.wait_for("round 1", &|r| r.request(1).is_some());
    let rid1 = rig.request(1).unwrap();
    // the request carries the tools the reactor offers, as OpenAI function specs (the claude connector's MCP shim reads `function`)
    let tools = rig.writes.iter().find(|w| w.0 == format!("membrane::LlmRequest:{rid1}") && w.1 == "tools").unwrap().2.as_array().unwrap().clone();
    assert!(!tools.is_empty(), "the reactor's tools are offered");
    let spec = rig.writes.iter().find(|w| w.0 == tools[0].as_str().unwrap() && w.1 == "spec").unwrap().2.clone();
    assert_eq!(spec["type"], "function");
    assert!(spec["function"]["name"].is_string());
    // the model calls a tool; the reactor runs it (through the seat) and sends round 2 of the SAME turn with the result
    let name = spec["function"]["name"].as_str().unwrap().to_string();
    rig.connector_says(&rid1, None, Some(json!({"name": name, "arguments": {}})));
    rig.wait_for("round 2", &|r| r.request(2).is_some());
    let rid2 = rig.request(2).unwrap();
    let turn = |rid: &str| rid.rsplit_once('-').unwrap().0.to_string();
    assert_eq!(turn(&rid1), turn(&rid2), "the same turn: {rid1} then {rid2}");
    assert_ne!(rid1, rid2);
}
