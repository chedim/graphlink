//! Protocol v2 over the real control rings (docs/events-v2.md): a value larger than the ring is chunked by the owner and reaches the replica whole; with a ring that takes only a
//! little at a time the owner's queue (`Shm::pending_bytes`) stays under its bound and the final state is delivered.
use std::collections::BTreeMap;

use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::Target;
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{ReaderLimits, Replica};
use graphlink_core::transport::Transport;
use graphlink_shm::Shm;
use serde_json::{json, Map, Value as J};

#[derive(Default)]
struct World { ents: BTreeMap<String, (f64, Map<String, J>)>, rev: f64 }
impl World { fn set(&mut self, eid: &str, prop: &str, v: J) { self.rev += 1.0; let e = self.ents.entry(eid.into()).or_insert((0.0, Map::new())); e.0 = self.rev; e.1.insert(prop.into(), v); } }
impl State for World {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> { self.ents.get(eid).cloned() }
    fn ids_under(&self, prefix: &str) -> Vec<String> { self.ents.keys().filter(|k| k.starts_with(prefix)).cloned().collect() }
}

fn me(ns: &str, initiator: bool) -> Me { Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support: vec![1, 2], initiator } }

/// both ends over one region: (owner link, owner ring, reader link, reader ring), hellos exchanged
fn rig(tag: &str, ring: usize) -> (Link, Shm, Link, Shm) {
    let name = format!("/gl-v2-{tag}-{}", std::process::id());
    let mut os = Shm::create(&name, ring).unwrap();
    let mut rs = Shm::attach(&name).unwrap();
    let (mut ol, mut rl) = (Link::new(me("owner", true)), Link::new(me("reader", false)));
    os.send(&ol.open()).unwrap(); rs.send(&rl.open()).unwrap();
    for _ in 0..4 {
        while let Some(f) = rs.recv().unwrap() { rl.receive(f); }
        while let Some(f) = os.recv().unwrap() { ol.receive(f); }
    }
    assert!(ol.is_open() && rl.is_open());
    (ol, os, rl, rs)
}

#[test]
fn a_value_larger_than_the_ring_reaches_the_replica_whole_through_real_rings() {
    let (mut ol, mut os, mut rl, mut rs) = rig("big", 4_096);
    let mut w = World::default();
    let big = "ab".repeat(100_000);        // 200 KB through a ring of 4 KB
    w.set("o::Doc:1", "text", json!(big)); w.set("o::Doc:1", "title", json!("t"));
    let lim = OwnerLimits { queue_bytes: 8_192, window: 1_000, stall_s: 60.0, frame_limit: os.frame_limit() };
    let mut owner = Owner::new(lim, 2, 0.0);
    owner.sub(Target::Prefix("o::".into()), None, &w);
    let mut replica = Replica::new(ReaderLimits { reassembly_bytes: 1_000_000 });
    let mut max_pending = 0;
    for turn in 0..100_000 {
        for f in owner.pump(&w, &mut ol, os.pending_bytes(), turn as f64) { os.send(&f).unwrap(); }
        max_pending = max_pending.max(os.pending_bytes());
        os.flush();
        while let Some(f) = rs.recv().unwrap() {
            let (events, _) = rl.receive(f);
            for e in events { if let Event::Op(op) = e { replica.apply(&op); } }
            let ack = rl.ack_frame().unwrap(); rs.send(&ack).unwrap();
        }
        while let Some(f) = os.recv().unwrap() { ol.receive(f); }
        if replica.get("o::Doc:1").map(|e| e.props.contains_key("text") && e.props.contains_key("title")).unwrap_or(false) { break; }
    }
    assert_eq!(replica.get("o::Doc:1").unwrap().props["text"], json!(big), "whole, though the ring is 4 KB");
    assert!(max_pending <= 8_192 + 4_096, "the transport's queue stayed under the bound plus one frame: {max_pending}");
}

#[test]
fn a_reader_that_reads_late_gets_the_final_value_and_the_owners_queue_never_passes_its_bound() {
    let (mut ol, mut os, mut rl, mut rs) = rig("slow", 2_048);
    let mut w = World::default();
    let lim = OwnerLimits { queue_bytes: 4_096, window: 1_000_000, stall_s: 60.0, frame_limit: os.frame_limit() };
    let mut owner = Owner::new(lim, 2, 0.0);
    owner.sub(Target::Prefix("o::".into()), None, &w);
    let mut replica = Replica::new(ReaderLimits { reassembly_bytes: 1_000_000 });
    let mut max_pending = 0;
    // 5,000 changes of a 100-byte value over 100 keys while the reader reads nothing
    for i in 0..5_000u32 {
        let key = format!("o::K:{}", i % 100);
        w.set(&key, "v", json!(format!("{i:0>100}"))); owner.changed(&key);
        for f in owner.pump(&w, &mut ol, os.pending_bytes(), i as f64 * 0.001) { os.send(&f).unwrap(); }
        max_pending = max_pending.max(os.pending_bytes());
    }
    assert!(max_pending <= 4_096 + 2_048, "the queue stayed under the bound plus one frame: {max_pending}");
    // the reader wakes up
    for turn in 0..100_000 {
        for f in owner.pump(&w, &mut ol, os.pending_bytes(), 10.0 + turn as f64) { os.send(&f).unwrap(); }
        os.flush();
        let mut got = false;
        while let Some(f) = rs.recv().unwrap() { got = true; let (events, _) = rl.receive(f); for e in events { if let Event::Op(op) = e { replica.apply(&op); } } let a = rl.ack_frame().unwrap(); rs.send(&a).unwrap(); }
        while let Some(f) = os.recv().unwrap() { ol.receive(f); }
        if !got && os.pending_bytes() == 0 && owner.pump(&w, &mut ol, 0, 0.0).is_empty() { break; }
    }
    for k in 0..100 { let key = format!("o::K:{k}"); assert_eq!(replica.get(&key).unwrap().props["v"], w.ents[&key].1["v"], "{key}"); }
}
