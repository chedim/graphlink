//! Shared by the tests that play the seat: it makes the control rings and its cell table first and sends its hello before the peer starts, the way the seat's driver does
//! (the same as membrama's tests/common). The fake `claude` is tests/fake_claude.py.
#![allow(dead_code)]
use graphlink_claude::handler::{Auth, Config, Handler};
use graphlink_claude::peer::Peer;
use graphlink_core::frame::V2;
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_shm::v2::{Side, V2Params};
use graphlink_shm::{remove_region, Shm};
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

pub const PARAMS: V2Params = V2Params { queue_bytes: 1 << 20, window: 64, stall_s: 60.0, reassembly_bytes: 1 << 20 };
/// the four numbers as the peer's command line takes them
pub const V2ARGS: [&str; 8] = ["--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"];
pub const KEY: &str = "sk-test-SECRET-123";
pub fn fake_claude() -> String { concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_claude.py").to_string() }
pub fn log_dir() -> String { std::env::var("FAKE_CLAUDE_DIR").unwrap() }

/// the environment the peer has: the API key, and the credentials the peer must keep from the child (set once for the process)
pub fn env_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("gc-fake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("FAKE_CLAUDE_DIR", &dir);
        std::env::set_var("ANTHROPIC_API_KEY", KEY);
        std::env::set_var("ANTHROPIC_AUTH_TOKEN", "tok");
        std::env::set_var("CLAUDE_CODE_USE_BEDROCK", "1");
        std::env::set_var("CLAUDE_CODE_OAUTH_TOKEN", "oauth");
    });
}
/// what the fake claude logged for the run tagged `tag`
pub fn logged(tag: &str) -> J {
    for _ in 0..200 {
        if let Ok(t) = std::fs::read_to_string(format!("{}/{tag}.json", log_dir())) { if let Ok(v) = serde_json::from_str(&t) { return v; } }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the fake claude logged nothing for {tag}")
}

pub fn config(auth: Auth) -> Config {
    env_once();
    Config { ns: "claude".into(), claude_bin: fake_claude(), model: "sonnet".into(), auth, term_wait: Duration::from_secs(5), exe: env!("CARGO_BIN_EXE_graphlink-claude").into(), chunk_bytes: 4093 }
}

pub struct FakeSeat { pub name: String, pub ctl: Shm, pub link: Link, pub side: Side }

impl FakeSeat {
    pub fn start(tag: &str) -> FakeSeat {
        let name = format!("gc{}{}", std::process::id() % 100000, tag);
        let _ = remove_region(&format!("/gl-{name}-ctl"));
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).expect("rings");
        let mut link = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![V2], initiator: true });
        ctl.send(&link.open()).unwrap();
        let side = Side::new(PARAMS, ctl.frame_limit(), V2, 0.0);
        FakeSeat { name, ctl, link, side }
    }
    pub fn peer(&self) -> Peer { Peer::attach(&self.name, "claude", PARAMS).expect("peer attaches") }
    /// the seat's turn: take what the peer sent (its exports into the seat's replica), answer the link, send what changed; returns the events
    pub fn step(&mut self) -> Vec<Event> {
        let mut seen = Vec::new();
        while let Some(f) = self.ctl.recv().unwrap() {
            let (events, reply) = self.link.receive(f);
            if let Some(r) = reply { self.ctl.send(&r).unwrap(); }
            for e in &events { if let Event::Op(op) = e { self.side.on_op(op); } }
            seen.extend(events);
        }
        if self.link.is_open() { self.side.drive_now(&mut self.ctl, &mut self.link, !seen.is_empty()).unwrap(); }
        seen
    }
    pub fn run(&mut self, peer: &mut Peer) -> Vec<Event> {
        let mut seen = Vec::new();
        for _ in 0..20 { peer.poll().unwrap(); seen.extend(self.step()); }
        seen
    }
    /// the seat's link answers whatever the peer sent, once
    pub fn pump(&mut self) { self.step(); }
    pub fn put(&mut self, eid: &str, prop: &str, value: J) { self.side.publish(eid, prop, &value); }
    pub fn retire(&mut self, eid: &str) { self.side.retire(eid); }
    /// what the peer exports, as the seat's replica holds it
    pub fn reader(&self) -> Reader<'_> { Reader(self) }

    // ---- the seat's chat request, as packs/chat_membrama.c1f writes it ----
    pub fn msg(&mut self, mid: &str, i: usize, role: &str, content: &str) {
        let e = format!("membrane::LlmMsg:{mid}:{i}");
        self.put(&e, "role", json!(role)); self.put(&e, "content", json!(content));
    }
    pub fn assistant_calls(&mut self, mid: &str, i: usize, calls: J) {
        let e = format!("membrane::LlmMsg:{mid}:{i}");
        self.put(&e, "role", json!("assistant")); self.put(&e, "content", json!(""));
        self.put(&e, "tool_calls", calls);
    }
    pub fn tools(&mut self, names: &[&str]) {
        for (i, n) in names.iter().enumerate() {
            self.put(&format!("membrane::LlmTool:door:{i}"), "spec", json!({"type": "function", "function": {"name": n, "description": format!("the {n} tool"), "parameters": {"type": "object", "properties": {"text": {"type": "string"}}}}}));
        }
    }
    /// the request of round `n` over `messages` messages and `tools` tools
    pub fn request(&mut self, mid: &str, n: usize, messages: usize, tools: usize) {
        let e = format!("membrane::LlmRequest:{mid}-{n}");
        self.put(&e, "server", json!("claude"));
        self.put(&e, "messages", json!((0..messages).map(|i| format!("membrane::LlmMsg:{mid}:{i}")).collect::<Vec<_>>()));
        self.put(&e, "tools", json!((0..tools).map(|i| format!("membrane::LlmTool:door:{i}")).collect::<Vec<_>>()));
        self.put(&e, "settings", json!({"max_new": 100}));
    }
    /// round 1: a system message, a user message, the tools, the request
    pub fn round1(&mut self, mid: &str, user: &str, tools: &[&str]) {
        self.msg(mid, 0, "system", "You are the graph.");
        self.msg(mid, 1, "user", user);
        self.tools(tools);
        self.request(mid, 1, 2, tools.len());
    }
}
impl Drop for FakeSeat { fn drop(&mut self) { let _ = remove_region(&format!("/gl-{}-ctl", self.name)); } }

/// the peer's exports as the seat sees them
pub struct Reader<'a>(&'a FakeSeat);
pub fn cell(r: &Reader, eid: &str, prop: &str) -> Option<J> { r.0.side.read(eid, prop) }

pub struct Rig { pub seat: FakeSeat, pub peer: Peer, pub h: Handler }
impl Rig {
    pub fn new(tag: &str) -> Rig { Rig::with(tag, Auth::ApiKey) }
    pub fn with(tag: &str, auth: Auth) -> Rig {
        let mut seat = FakeSeat::start(tag); let mut peer = seat.peer(); seat.run(&mut peer);
        Rig { seat, peer, h: Handler::new(config(auth)) }
    }
    pub fn tick(&mut self) { self.h.tick(&mut self.peer).unwrap(); self.seat.step(); }
    /// ticks until `cond` holds on the peer's table (a minute at most: the fake is fast; a hung test is a failing one)
    pub fn until(&mut self, what: &str, cond: impl Fn(&Reader) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            self.tick();
            if cond(&self.seat.reader()) { return; }
            assert!(Instant::now() < end, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    pub fn until_state(&mut self, rid: &str, state: &str) {
        let e = format!("claude::Reply:{rid}"); let s = json!(state);
        self.until(&format!("{e} state {state}"), |r| cell(r, &e, "state") == Some(s.clone()));
    }
    pub fn ticks(&mut self, n: usize) { for _ in 0..n { self.tick(); std::thread::sleep(Duration::from_millis(10)); } }
}
