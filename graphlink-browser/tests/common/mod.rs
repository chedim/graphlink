//! The seat as the tests play it: the shared v2 fake seat (graphlink_shm::testing) with this peer's namespace.
#![allow(dead_code)]
use graphlink_browser::peer::Peer;
pub use graphlink_shm::testing::{cell, Reader, PARAMS, V2ARGS};

pub const NS: &str = "browser";

pub struct FakeSeat(pub graphlink_shm::testing::FakeSeat);
impl std::ops::Deref for FakeSeat { type Target = graphlink_shm::testing::FakeSeat; fn deref(&self) -> &Self::Target { &self.0 } }
impl std::ops::DerefMut for FakeSeat { fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 } }
impl FakeSeat {
    pub fn start(tag: &str) -> FakeSeat { FakeSeat(graphlink_shm::testing::FakeSeat::start("sb", tag)) }
    pub fn peer(&self) -> Peer { self.0.peer(NS) }
}

pub mod site;
use graphlink_browser::bridge::Bridge;
use serde_json::Value as J;
use std::time::{Duration, Instant};

/// The browser the tests drive, or None (the test then says so and passes): `CHROME`, else the usual places.
pub fn chrome() -> Option<String> {
    let found = graphlink_browser::chrome::find(None).ok();
    if found.is_none() { eprintln!("SKIPPED: no Chrome or Chromium found (set CHROME=<path>); the browser tests did not run"); }
    found
}

pub struct Rig { pub seat: FakeSeat, pub b: Bridge }
impl Rig {
    pub fn new(tag: &str, chrome: Option<String>) -> Rig {
        let mut seat = FakeSeat::start(tag);
        let mut b = Bridge::new(seat.peer(), NS, chrome);
        for _ in 0..30 { b.tick(0.0).unwrap(); seat.pump(); }
        Rig { seat, b }
    }
    pub fn tick(&mut self) { self.b.tick(0.0).unwrap(); self.seat.pump(); }
    pub fn cell(&self, id: &str, prop: &str) -> Option<J> { self.seat.cell(&format!("{NS}::{id}"), prop) }
    pub fn write(&mut self, id: &str, props: J) { self.seat.write(&format!("w-{id}"), &format!("{NS}::{id}"), "", serde_json::json!({"props": props})); }
    /// Turn until `f` holds of the cell (8 s at most: a test's own bound, the peer has none).
    pub fn until(&mut self, what: &str, f: impl Fn(&Rig) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            self.tick();
            if f(self) { return; }
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    pub fn text_has(&self, id: &str, s: &str) -> bool { self.cell(id, "text").and_then(|v| v.as_str().map(|t| t.contains(s))).unwrap_or(false) }
    /// The id of the element with this role and text (a part of it).
    pub fn element(&self, id: &str, role: &str, text: &str) -> Option<u64> {
        self.cell(id, "elements")?.as_array()?.iter().find(|e| e["role"] == role && e["text"].as_str().is_some_and(|t| t.contains(text)))?["id"].as_u64()
    }
    pub fn open(&mut self, key: &str, url: &str) {
        self.write(&format!("Page:{key}"), serde_json::json!({"url": url}));
        let id = format!("Page:{key}");
        self.until("the page is ok", |r| r.cell(&id, "status") == Some(serde_json::json!("ok")));
    }
    pub fn act(&mut self, key: &str, kind: &str, n: u32, props: J) -> J {
        let id = format!("Page:{key}:{kind}:{n}");
        self.write(&id, props);
        self.until("the act answers", |r| r.cell(&id, "ok").is_some());
        self.cell(&id, "result").unwrap_or(J::Null)
    }
}
