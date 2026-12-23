//! The OS peer's table is a fixed number of slots, and a host's processes come and go (#1143). A node that is gone is retired; its slots become `Gone` and are REUSED once the seat has
//! acknowledged them (graphlink docs/shared-memory.md, 4b). Without that, a host that ran more short-lived processes than the table has slots filled it and every later one was lost.
mod common;
use common::*;
use graphlink_os::bridge::Bridge;
use graphlink_os::observe::{entity_id, Node, Source};
use graphlink_os::peer::Numbers;
use graphlink_shm::cells::Reclaim;
use serde_json::{json, Value as J};
use std::sync::{Arc, Mutex};

const SMALL: Numbers = Numbers { slots: 64, key_cap: 128, val_cap: 4096, epoch: 1, spins: 1_000_000, depth: 32 };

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

fn proc(n: u64) -> Node { Node::new(entity_id(NS, "Process", &n.to_string())).set("pid", n).set("name", "worker") }
fn eid(n: u64) -> String { entity_id(NS, "Process", &n.to_string()) }

#[test]
fn short_lived_nodes_far_beyond_the_table_never_fill_it() {
    let nodes = Arc::new(Mutex::new(Vec::new()));
    let mut seat = FakeSeat::start_with("reclaim", &SMALL);
    let mut bridge = Bridge::new(seat.peer_with(&SMALL), NS, vec![Box::new(Fake(nodes.clone()))], graphlink_os::proc::Jobs::new().max_jobs(8).out_cap(1500).run_timeout_s(30.0));
    let mut rec = Reclaim::new();
    let step = |bridge: &mut Bridge, seat: &mut FakeSeat, rec: &mut Reclaim| {
        bridge.tick(100.0).unwrap();
        seat.pump();
        // the seat's turn, as cliffvm's driver does it: read the peer's table, then say what was seen and reuse what the peer acknowledged
        let r = seat.reader();
        let seen = Reclaim::before(&r);
        let _ = (cell(&r, "x", "y"), seen);
        rec.after(seen, &r, &mut seat.table, 1_000_000, 32).unwrap();
    };
    for _ in 0..20 { step(&mut bridge, &mut seat, &mut rec); }
    // each generation: three live processes (4 cells each: its own, pid, name, and the metadata make ~6); 200 generations are 600 nodes, ~3600 cells, for a table of 64 slots
    let mut last = 0;
    for g in 0..200u64 {
        let ids: Vec<u64> = (0..3).map(|i| g * 3 + i).collect();
        *nodes.lock().unwrap() = ids.iter().map(|n| proc(*n)).collect();
        for _ in 0..4 { step(&mut bridge, &mut seat, &mut rec); }
        last = g * 3 + 2;
        let r = seat.reader();
        assert_eq!(cell(&r, &eid(last), "pid"), Some(json!(last)), "generation {g}: the newest process is in the table (a full table would have lost it)");
    }
    let r = seat.reader();
    assert_eq!(cell(&r, &eid(last), "name"), Some(J::String("worker".into())));
}
