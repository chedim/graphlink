//! The seat as the tests of the peer crates play it (docs/events-v2.md): it makes the control rings first and says its hello before the peer starts, the way the seat's driver does, then owns what the seat
//! exports and replicates what the peer shows. One copy for every peer crate's tests.
use graphlink_core::frame::{Op, V2};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use serde_json::Value as J;

use crate::peer::Peer;
use crate::v2::{Side, V2Params};
use crate::{remove_region, Shm};

/// the owner's four numbers the tests use (a test of a bound uses its own)
pub const PARAMS: V2Params = V2Params { queue_bytes: 1 << 20, window: 64, stall_s: 60.0, reassembly_bytes: 1 << 20 };
/// the same numbers as a peer's command line takes them
pub const V2ARGS: [&str; 8] = ["--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"];

pub struct FakeSeat { pub name: String, pub ctl: Shm, pub link: Link, pub side: Side, pub events: Vec<Event> }

impl FakeSeat {
    /// the rings `/gl-<prefix><pid><tag>-ctl` made, the hello said
    pub fn start(prefix: &str, tag: &str) -> FakeSeat { FakeSeat::start_with(prefix, tag, PARAMS) }
    pub fn start_with(prefix: &str, tag: &str, p: V2Params) -> FakeSeat {
        let name = format!("{prefix}{}{tag}", std::process::id() % 100000);
        let _ = remove_region(&format!("/gl-{name}-ctl"));
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).expect("rings");
        let mut link = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![V2], initiator: true });
        ctl.send(&link.open()).unwrap();
        let side = Side::new(p, ctl.frame_limit(), V2, 0.0);
        FakeSeat { name, ctl, link, side, events: Vec::new() }
    }
    /// a peer of namespace `ns` attached to the rings
    pub fn peer(&self, ns: &str) -> Peer { Peer::attach(&self.name, ns, "test peer", PARAMS).expect("peer attaches") }
    /// the seat's turn: take what the peer sent (its exports into the replica), answer the link, send what changed; the events are kept in `events` and returned
    pub fn step(&mut self) -> Vec<Event> {
        let mut seen = Vec::new();
        while let Some(f) = self.ctl.recv().unwrap() {
            let (events, reply) = self.link.receive(f);
            if let Some(r) = reply { self.ctl.send(&r).unwrap(); }
            for e in &events { if let Event::Op(op) = e { self.side.on_op(op); } }
            seen.extend(events);
        }
        if self.link.is_open() { self.side.drive_now(&mut self.ctl, &mut self.link, !seen.is_empty()).unwrap(); }
        self.events.extend(seen.iter().cloned());
        seen
    }
    pub fn pump(&mut self) { self.step(); }
    /// the seat shows a prop of a node of its own
    pub fn put(&mut self, eid: &str, prop: &str, value: J) { self.side.publish(eid, prop, &value); }
    /// the seat's node goes away
    pub fn retire(&mut self, eid: &str) { self.side.retire(eid); }
    /// the seat sends a write for a node of the peer's namespace
    pub fn write(&mut self, wid: &str, id: &str, prop: &str, value: J) {
        let frame = self.link.send(vec![Op::Wr { wid: wid.into(), id: id.into(), prop: prop.into(), value }]).expect("the link is open");
        self.ctl.send(&frame).unwrap();
    }
    /// the seat sends the writes of ONE setter run to this peer as ONE frame op (`Op::WrBatch`, what the seat does for two or more writes; one write is a plain `Wr`)
    pub fn write_batch(&mut self, wid: &str, writes: &[(&str, &str, J)]) {
        let op = if let [(id, prop, value)] = writes { Op::Wr { wid: wid.into(), id: id.to_string(), prop: prop.to_string(), value: value.clone() } }
            else { Op::WrBatch { wid: wid.into(), writes: writes.iter().map(|(i, p, v)| (i.to_string(), p.to_string(), v.clone())).collect() } };
        let frame = self.link.send(vec![op]).expect("the link is open");
        self.ctl.send(&frame).unwrap();
    }
    /// the verdicts the peer sent for `wid` (`None` accepted, `Some(why)` refused): a write, a batch included, is answered once
    pub fn receipts(&self, wid: &str) -> Vec<Option<String>> {
        self.ops().into_iter().filter_map(|o| match o { Op::Res { wid: w, refused } if w == wid => Some(refused), _ => None }).collect()
    }
    /// what the peer shows, as the seat's replica holds it
    pub fn read(&self, eid: &str, prop: &str) -> Option<J> { self.side.read(eid, prop) }
    /// the latest value of a prop the peer shows, or `None` when it is not there (or is gone)
    pub fn cell(&self, eid: &str, prop: &str) -> Option<J> { self.side.read(eid, prop) }
    /// what the peer shows whose node id starts with `prefix`: `(node id, prop, value)`
    pub fn scan(&self, prefix: &str) -> Vec<(String, String, J)> { self.side.scan(prefix) }
    pub fn reader(&self) -> Reader<'_> { Reader(self) }
    /// the ops (not exports) the peer sent
    pub fn ops(&self) -> Vec<Op> { self.events.iter().filter_map(|e| if let Event::Op(o) = e { Some(o.clone()) } else { None }).collect() }
}
impl Drop for FakeSeat { fn drop(&mut self) { let _ = remove_region(&format!("/gl-{}-ctl", self.name)); } }

/// what the peer shows, as the seat sees it
pub struct Reader<'a>(pub &'a FakeSeat);
impl Reader<'_> { pub fn get(&self, eid: &str, prop: &str) -> Option<J> { self.0.side.read(eid, prop) } }
pub fn cell(r: &Reader, eid: &str, prop: &str) -> Option<J> { r.get(eid, prop) }
