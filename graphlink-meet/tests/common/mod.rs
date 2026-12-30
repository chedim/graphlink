//! The seat as the tests play it: the shared v2 fake seat (graphlink_shm::testing) with this peer's namespace, and the fake meeting.
#![allow(dead_code)]
use graphlink_meet::bridge::Bridge;
use graphlink_meet::{Config, Peer};
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

pub mod fake;
pub use fake::Fake;

pub const NS: &str = "meet";

/// The browser the tests drive, or None (the test then says so and passes): `CHROME`, else the usual places.
pub fn chrome() -> Option<String> {
    let found = graphlink_browser::chrome::find(None).ok();
    if found.is_none() { eprintln!("SKIPPED: no Chrome or Chromium found (set CHROME=<path>); the meet tests did not run"); }
    found
}

pub struct Rig { pub seat: graphlink_shm::testing::FakeSeat, pub b: Bridge, pub fake: Fake, wid: u32 }
impl Rig {
    pub fn new(tag: &str, chrome: String) -> Rig { Rig::with(tag, chrome, |_| {}) }
    pub fn with(tag: &str, chrome: String, f: impl FnOnce(&mut Config)) -> Rig {
        let fake = Fake::start();
        let mut seat = graphlink_shm::testing::FakeSeat::start("sm", tag);
        let mut cfg = Config { chrome: Some(chrome), also_allow: Some(fake.base.clone()), ..Config::default() };
        f(&mut cfg);
        let peer: Peer = seat.peer(NS);
        let mut b = Bridge::new(peer, NS, cfg);
        for _ in 0..30 { b.tick(0.0).unwrap(); seat.pump(); }
        Rig { seat, b, fake, wid: 0 }
    }
    pub fn tick(&mut self) { self.b.tick(0.0).unwrap(); self.seat.pump(); }
    pub fn cell(&self, id: &str, prop: &str) -> Option<J> { self.seat.cell(&format!("{NS}::{id}"), prop) }
    fn next_wid(&mut self) -> String { self.wid += 1; format!("w{}", self.wid) }
    /// create with props, in one write
    pub fn create(&mut self, id: &str, props: J) { let w = self.next_wid(); self.seat.write(&w, &format!("{NS}::{id}"), "", json!({"props": props})); }
    /// one write of one prop (the seat's door makes an entity so)
    pub fn put(&mut self, id: &str, prop: &str, v: J) -> String { let w = self.next_wid(); self.seat.write(&w, &format!("{NS}::{id}"), prop, v); w }
    pub fn delete(&mut self, id: &str) { let w = self.next_wid(); self.seat.write(&w, &format!("{NS}::{id}"), "", J::Null); }
    pub fn refused(&self, w: &str) -> bool { self.seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == w)) }
    /// Turn until `f` holds (20 s at most: a test's own bound, the peer has none).
    pub fn until(&mut self, what: &str, f: impl Fn(&Rig) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            self.tick();
            if f(self) { return; }
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    pub fn status(&self, key: &str) -> Option<String> { self.cell(&format!("Meeting:{key}"), "status").and_then(|v| v.as_str().map(String::from)) }
    pub fn until_status(&mut self, key: &str, want: &str) { let k = key.to_string(); let w = want.to_string(); self.until(&format!("status {want}"), move |r| r.status(&k).as_deref() == Some(w.as_str())); }
    /// join the fake meeting as `key` with a guest name and wait until joined
    pub fn join(&mut self, key: &str) {
        let url = self.fake.url();
        self.create(&format!("Meeting:{key}"), json!({"url": url, "name": "Memo"}));
        self.until_status(key, "joined");
    }
    pub fn act(&mut self, key: &str, kind: &str, n: u32, props: J) -> (bool, String) {
        let id = format!("Meeting:{key}:{kind}:{n}");
        self.create(&id, props);
        self.until("the act answers", |r| r.cell(&id, "ok").is_some());
        (self.cell(&id, "ok") == Some(json!(true)), self.cell(&id, "result").and_then(|v| v.as_str().map(String::from)).unwrap_or_default())
    }
}
