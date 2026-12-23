//! Push all, and a commit is one group (docs/events-v2.md sections 2b and 2c; docs/frames.md). The owner pushes every change of an entity it exports to every linked peer with no
//! subscription; the state it describes says what is exported (the link reads no class names); what a round changed goes as the `val`s of one round number `t` closed by `end {t}`,
//! and the receiver applies a group whole. Over real `Link`s and in-memory pipes; no sleeps, no real clock.
use std::collections::{BTreeMap, BTreeSet};

use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::{Frame, Op, ValBody};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{Change, ReaderLimits, Replica, Seen};
use serde_json::{json, Map, Value as J};

fn me(ns: &str, initiator: bool) -> Me { Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support: vec![1, 2], initiator } }

/// the owner's graph: eid -> (revision, props), and which entities it exports
#[derive(Default)]
struct World { ents: BTreeMap<String, (f64, Map<String, J>)>, exported: BTreeSet<String>, rev: f64 }
impl World {
    fn set(&mut self, eid: &str, prop: &str, v: J) { self.rev += 1.0; let e = self.ents.entry(eid.into()).or_insert((0.0, Map::new())); e.0 = self.rev; e.1.insert(prop.into(), v); }
    fn export(&mut self, eid: &str) { self.exported.insert(eid.into()); }
}
impl State for World {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> { self.ents.get(eid).cloned() }
    fn is_exported(&self, eid: &str) -> bool { self.exported.contains(eid) }
    fn exported_ids(&self) -> Vec<String> { self.exported.iter().filter(|e| self.ents.contains_key(*e)).cloned().collect() }
}

fn limits(frame_limit: usize) -> OwnerLimits { OwnerLimits { queue_bytes: 1_000_000, window: 1_000, stall_s: 60.0, frame_limit } }
fn connect() -> (Link, Link) {
    let mut o = Link::new(me("owner", true));
    let mut r = Link::new(me("reader", false));
    let (ho, hr) = (o.open(), r.open());
    let (eo, _) = o.receive(hr); let (er, _) = r.receive(ho);
    assert!(matches!(eo[0], Event::Opened { .. }) && matches!(er[0], Event::Opened { .. }));
    (o, r)
}
fn pump_all(owner: &mut Owner, w: &World, link: &mut Link) -> Vec<Frame> {
    let mut all = vec![];
    loop { let f = owner.pump(w, link, 0, 0.0); if f.is_empty() { break; } all.extend(f); }
    all
}
/// frames to the reader, in order; the changes the replica reports after each op
fn deliver(frames: &[Frame], reader: &mut Link, replica: &mut Replica) -> Vec<Vec<Change>> {
    let mut seen = vec![];
    for f in frames {
        let (events, _) = reader.receive(f.clone());
        for e in events { if let Event::Op(op) = e { seen.push(replica.apply(&op)); } }
    }
    seen
}
fn replica() -> Replica { Replica::new(ReaderLimits { reassembly_bytes: 1_000_000 }) }
fn ops(frames: &[Frame]) -> Vec<&Op> { frames.iter().flat_map(|f| f.ops.iter()).collect() }

#[test]
fn a_change_of_an_exported_entity_reaches_a_peer_that_never_subscribed() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    w.set("o::Process:a", "status", json!("running")); w.export("o::Process:a");
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    owner.join(&w);
    let mut rep = replica();
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    assert_eq!(rep.get("o::Process:a").unwrap().props["status"], json!("running"));
    w.set("o::Process:a", "status", json!("done")); owner.changed("o::Process:a"); owner.commit(1);
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    assert_eq!(rep.get("o::Process:a").unwrap().props["status"], json!("done"), "no `sub` was ever sent or taken");
}

#[test]
fn an_entity_that_is_not_exported_is_never_sent() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    w.set("o::Process:a", "status", json!("running")); w.export("o::Process:a");
    w.set("o::Secret:s", "key", json!("hunter2"));
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    owner.join(&w);
    owner.changed("o::Secret:s"); owner.commit(1);
    let frames = pump_all(&mut owner, &w, &mut ol);
    let mut rep = replica();
    deliver(&frames, &mut rl, &mut rep);
    assert!(rep.get("o::Secret:s").is_none(), "never sent");
    assert!(!ops(&frames).iter().any(|o| matches!(o, Op::Val { id, .. } if id == "o::Secret:s")), "not on the wire either");
}

#[test]
fn a_peer_that_joins_late_gets_the_current_state_of_everything_exported_and_then_the_changes() {
    let mut w = World::default();
    for i in 0..3 { let e = format!("o::Process:{i}"); w.set(&e, "n", json!(i)); w.export(&e); }
    w.set("o::Process:0", "n", json!(10));   // history the late peer never saw
    let (mut ol, mut rl) = connect();
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    owner.join(&w);
    let mut rep = replica();
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    assert_eq!((rep.len(), rep.get("o::Process:0").unwrap().props["n"].clone()), (3, json!(10)), "the current state, not the history");
    w.set("o::Process:1", "n", json!(11)); owner.changed("o::Process:1"); owner.commit(1);
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    assert_eq!(rep.get("o::Process:1").unwrap().props["n"], json!(11));
}

#[test]
fn a_foreign_read_is_pending_before_the_first_group_and_absent_after_it_if_the_owner_exports_no_such_entity() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    w.set("o::Process:a", "status", json!("running")); w.export("o::Process:a");
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    let mut rep = replica();
    assert!(matches!(rep.read("o::Process:a"), Seen::Pending), "nothing has arrived: the reasoned null `pending`");
    owner.join(&w);
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    assert!(matches!(rep.read("o::Process:a"), Seen::Value(_)));
    assert!(matches!(rep.read("o::Process:nope"), Seen::Absent), "the owner's state is replayed and has no such entity");
}

#[test]
fn what_a_round_changed_is_one_group_and_the_receiver_applies_it_whole() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    for e in ["o::A:1", "o::B:1"] { w.set(e, "v", json!(0)); w.export(e); }
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    owner.join(&w);
    let mut rep = replica();
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    // one setter run wrote to two entities: its round is group 7
    w.set("o::A:1", "v", json!(1)); w.set("o::B:1", "v", json!(1));
    owner.changed("o::A:1"); owner.changed("o::B:1"); owner.commit(7);
    let frames = pump_all(&mut owner, &w, &mut ol);
    let all = ops(&frames);
    assert!(all.iter().filter(|o| matches!(o, Op::Val { .. })).all(|o| matches!(o, Op::Val { t: Some(7), .. })), "every val carries the round");
    assert!(matches!(all.last(), Some(Op::End { t: 7 })), "and the group is closed");
    // the reader has taken everything but the `end`: it still shows the old state
    let mut cut = frames.clone(); let last = cut.pop().unwrap();
    deliver(&cut, &mut rl, &mut rep);
    assert_eq!((rep.get("o::A:1").unwrap().props["v"].clone(), rep.get("o::B:1").unwrap().props["v"].clone()), (json!(0), json!(0)), "no half of the group is visible");
    let changes = deliver(&[last], &mut rl, &mut rep);
    assert_eq!((rep.get("o::A:1").unwrap().props["v"].clone(), rep.get("o::B:1").unwrap().props["v"].clone()), (json!(1), json!(1)), "the whole group, at the end");
    assert_eq!(changes.iter().flatten().count(), 2, "reported together");
}

#[test]
fn a_group_that_spans_frames_is_still_one_group() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    for i in 0..40 { let e = format!("o::E:{i}"); w.set(&e, "v", json!("x".repeat(100))); w.export(&e); }
    let mut owner = Owner::new(limits(600), 2, 0.0);
    owner.join(&w);
    owner.commit(1);
    let frames = pump_all(&mut owner, &w, &mut ol);
    assert!(frames.len() > 3, "more than one frame: {}", frames.len());
    assert_eq!(ops(&frames).iter().filter(|o| matches!(o, Op::End { .. })).count(), 1, "one end for the group");
    let mut rep = replica();
    let (head, tail) = frames.split_at(frames.len() - 1);
    deliver(head, &mut rl, &mut rep);
    assert_eq!(rep.len(), 0, "nothing shows before the end");
    deliver(tail, &mut rl, &mut rep);
    assert_eq!(rep.len(), 40);
}

#[test]
fn a_run_that_was_undone_sends_nothing() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    w.set("o::A:1", "v", json!(0)); w.export("o::A:1");
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    owner.join(&w);
    let mut rep = replica();
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    // the run wrote v = 1 and was undone: the engine restored v = 0 (a new revision, the same values) and marked the entity
    w.set("o::A:1", "v", json!(1)); w.set("o::A:1", "v", json!(0));
    owner.changed("o::A:1"); owner.commit(2);
    assert!(pump_all(&mut owner, &w, &mut ol).is_empty(), "the entity holds what the reader was last sent");
}

#[test]
fn a_group_cut_short_by_a_resync_is_dropped() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    w.set("o::A:1", "v", json!(0)); w.export("o::A:1");
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    owner.join(&w);
    let mut rep = replica();
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    w.set("o::A:1", "v", json!(1)); owner.changed("o::A:1"); owner.commit(3);
    let mut frames = pump_all(&mut owner, &w, &mut ol);
    frames.pop();   // the `end` never arrives
    deliver(&frames, &mut rl, &mut rep);
    rep.resync();
    assert_eq!(rep.get("o::A:1").unwrap().props["v"], json!(0), "the half group is gone");
}

#[test]
fn a_write_batch_and_the_group_ops_survive_encode_then_decode() {
    let f = Frame { v: 2, n: 1, ack: 0, ops: vec![
        Op::Wr { wid: "w1".into(), id: "o::Process:a".into(), prop: "kill".into(), value: json!(true) },
        Op::WrBatch { wid: "w2".into(), writes: vec![("o::Process:a".into(), "spawn".into(), json!({"cmd": "uname"})), ("o::Process:b".into(), "note".into(), json!("x"))] },
        Op::Val { id: "o::A:1".into(), r: 3.0, t: Some(7), rid: None, body: ValBody::Props(json!({"v": 1})) },
        Op::End { t: 7 },
    ] };
    assert_eq!(Frame::decode(&f.encode()).unwrap(), f);
}

#[test]
fn a_reader_that_does_not_keep_up_costs_one_entry_per_entity_not_one_per_round() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    w.set("o::A:1", "v", json!(0)); w.export("o::A:1");
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    owner.join(&w);
    let mut rep = replica();
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    for t in 1..=1_000u64 { w.set("o::A:1", "v", json!(t)); owner.changed("o::A:1"); owner.commit(t); }
    let frames = pump_all(&mut owner, &w, &mut ol);
    let all = ops(&frames);
    assert_eq!(all.iter().filter(|o| matches!(o, Op::Val { .. })).count(), 1, "one val for a thousand rounds");
    assert!(matches!(all.last(), Some(Op::End { t: 1_000 })), "tagged with the latest round");
    deliver(&frames, &mut rl, &mut rep);
    assert_eq!(rep.get("o::A:1").unwrap().props["v"], json!(1_000));
}

#[test]
fn a_chunked_value_applies_with_its_group_not_before() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    w.set("o::A:1", "v", json!(0)); w.set("o::B:1", "text", json!("y".repeat(5_000))); w.export("o::A:1"); w.export("o::B:1");
    let mut owner = Owner::new(limits(600), 2, 0.0);
    owner.join(&w);
    let frames = pump_all(&mut owner, &w, &mut ol);
    assert!(ops(&frames).iter().any(|o| matches!(o, Op::Chunk { t: Some(0), .. })), "the pieces carry the round");
    let mut rep = replica();
    let (head, tail) = frames.split_at(frames.len() - 1);
    deliver(head, &mut rl, &mut rep);
    assert!(rep.get("o::B:1").is_none() && rep.get("o::A:1").is_none(), "nothing of the group shows, the whole value included");
    deliver(tail, &mut rl, &mut rep);
    assert_eq!(rep.get("o::B:1").unwrap().props["text"].as_str().unwrap().len(), 5_000);
    assert_eq!(rep.get("o::A:1").unwrap().props["v"], json!(0));
}

#[test]
fn a_group_made_only_of_the_pieces_of_a_big_value_still_ends() {
    let (mut ol, mut rl) = connect();
    let mut w = World::default();
    w.set("o::B:1", "text", json!("y".repeat(5_000))); w.export("o::B:1");
    let mut owner = Owner::new(limits(600), 2, 0.0);
    owner.join(&w);
    let frames = pump_all(&mut owner, &w, &mut ol);
    assert!(matches!(ops(&frames).last(), Some(Op::End { t: 0 })), "the end follows the last piece");
    let mut rep = replica();
    deliver(&frames, &mut rl, &mut rep);
    assert_eq!(rep.get("o::B:1").unwrap().props["text"].as_str().unwrap().len(), 5_000);
}

#[test]
fn a_peer_that_exports_nothing_still_ends_its_first_round_so_a_read_of_anything_of_it_is_absent_not_pending() {
    let (mut ol, mut rl) = connect();
    let w = World::default();
    let mut owner = Owner::new(limits(2_000), 2, 0.0);
    owner.join(&w);
    let mut rep = replica();
    assert!(matches!(rep.read("o::File:a"), Seen::Pending));
    deliver(&pump_all(&mut owner, &w, &mut ol), &mut rl, &mut rep);
    assert!(matches!(rep.read("o::File:a"), Seen::Absent), "the owner's state is in: it has no such entity");
}
