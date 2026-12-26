//! A fake source through the bridge: a node appears (its props reach the seat), only what changed is sent, a node that is gone is retired, the metadata rides along,
//! and the seat cannot write. Nothing here reads the host.
mod common;
use common::*;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use graphlink_os::bridge::Bridge;
use graphlink_os::observe::{entity_id, Node, Source};
use serde_json::{json, Value as J};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Fake(Arc<Mutex<Vec<Node>>>);
impl Source for Fake {
    fn observe(&mut self, _ns: &str, now: f64, out: &mut Vec<Node>) {
        for n in self.0.lock().unwrap().iter() {
            let mut c = Node::new(n.eid.clone());
            for (k, v) in &n.props { c = c.set(k, v.clone()); }
            out.push(c.meta("fake", now));
        }
    }
}

struct Rig { seat: FakeSeat, bridge: Bridge, nodes: Arc<Mutex<Vec<Node>>> }
impl Rig {
    fn new(tag: &str, nodes: Vec<Node>) -> Rig {
        let nodes = Arc::new(Mutex::new(nodes));
        let mut seat = FakeSeat::start(tag);
        let peer = seat.peer();
        let mut bridge = Bridge::new(peer, NS, vec![Box::new(Fake(nodes.clone()))], graphlink_os::proc::Jobs::new().max_jobs(8).out_cap(1500).run_timeout_s(30.0));
        // the peer takes the seat's hello and sends its own; the seat's link answers
        for _ in 0..20 { bridge.tick(100.0).unwrap(); seat.pump(); }
        Rig { seat, bridge, nodes }
    }
    fn ticks(&mut self) { for _ in 0..5 { self.bridge.tick(100.0).unwrap(); self.seat.pump(); } }
    fn set(&self, nodes: Vec<Node>) { *self.nodes.lock().unwrap() = nodes; }
}

fn host(n: &str) -> Node { Node::new(entity_id(NS, "Host", "main")).set("hostname", n).set("uptime_s", 12u64) }
fn host_eid() -> String { entity_id(NS, "Host", "main") }
fn uptime(rig: &Rig) -> Option<u64> { rig.seat.cell(&host_eid(), "uptime_s").and_then(|v: J| v.as_u64()) }

#[test]
fn a_node_is_an_entity_with_its_props_and_its_metadata() {
    let mut rig = Rig::new("appear", vec![host("laptop")]);
    rig.ticks();
    assert_eq!(rig.seat.cell(&host_eid(), "hostname"), Some(json!("laptop")));
    assert!(rig.seat.cell(&host_eid(), "source").is_some(), "the source rides along");
    assert!(rig.seat.cell(&host_eid(), "observed_at").is_some(), "and the time it was read");
}

#[test]
fn a_change_reaches_the_seat_and_the_props_that_did_not_change_stay() {
    let mut rig = Rig::new("chg", vec![host("laptop")]);
    rig.ticks();
    rig.set(vec![Node::new(host_eid()).set("hostname", "laptop").set("uptime_s", 99u64)]);
    rig.ticks();
    assert_eq!(uptime(&rig), Some(99));
    assert_eq!(rig.seat.cell(&host_eid(), "hostname"), Some(json!("laptop")));
}

#[test]
fn a_node_that_is_gone_is_retired() {
    let mut rig = Rig::new("gone", vec![host("laptop")]);
    rig.set(vec![host("laptop"), Node::new(entity_id(NS, "Process", "7@1")).set("pid", 7u64)]);
    rig.ticks();
    assert_eq!(rig.seat.cell(&entity_id(NS, "Process", "7@1"), "pid"), Some(json!(7)));
    rig.set(vec![host("laptop")]);   // the process ended
    rig.ticks();
    assert_eq!(rig.seat.cell(&entity_id(NS, "Process", "7@1"), "pid"), None, "the gone node is gone to the seat");
    assert_eq!(rig.seat.cell(&host_eid(), "hostname"), Some(json!("laptop")), "the node that stayed is untouched");
}

#[test]
fn the_seat_cannot_write_and_is_told_so() {
    let mut rig = Rig::new("ro", vec![host("laptop")]);
    rig.ticks();
    rig.seat.write("w1", &host_eid(), "hostname", json!("hacked"));
    rig.ticks(); rig.ticks();
    let refused = rig.seat.events.iter().find_map(|e| if let Event::Op(Op::Res { wid, refused }) = e { (wid == "w1").then(|| refused.clone()) } else { None });
    let why = refused.expect("the peer answers the write").expect("and refuses it");
    assert!(why.contains("read-only"), "the refusal says why: {why}");
    assert_eq!(rig.seat.cell(&host_eid(), "hostname"), Some(json!("laptop")), "nothing changed");
}
