//! Protocol v2, events only (docs/events-v2.md): a replica per side fed by `val` events, owner-side coalescing with a bounded queue, resync by replay, the `ack` window and the
//! stalled-reader rule on an injectable clock, transparent chunking with a bounded reassembly. Over real `Link`s and in-memory pipes; no sleeps, no real clock.
use std::collections::BTreeMap;

use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::{Frame, Op, Target, ValBody};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{Change, Replica, ReaderLimits};
use serde_json::{json, Map, Value as J};

fn me(ns: &str, support: Vec<u32>, initiator: bool) -> Me { Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support, initiator } }

/// the owner's graph, as the owner sees it: eid -> (revision, props)
#[derive(Default)]
struct World { ents: BTreeMap<String, (f64, Map<String, J>)>, rev: f64 }
impl World {
    fn set(&mut self, eid: &str, prop: &str, v: J) { self.rev += 1.0; let e = self.ents.entry(eid.into()).or_insert((0.0, Map::new())); e.0 = self.rev; e.1.insert(prop.into(), v); }
    fn remove(&mut self, eid: &str) { self.ents.remove(eid); }
}
impl State for World {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> { self.ents.get(eid).cloned() }
    fn ids_under(&self, prefix: &str) -> Vec<String> { self.ents.keys().filter(|k| k.starts_with(prefix)).cloned().collect() }
}

fn limits() -> OwnerLimits { OwnerLimits { queue_bytes: 4_096, window: 64, stall_s: 60.0, frame_limit: 2_000 } }
fn reader_limits() -> ReaderLimits { ReaderLimits { reassembly_bytes: 1_000_000 } }

/// two links that have exchanged their hellos: (owner side, reader side), both open
fn connect(owner_support: Vec<u32>, reader_support: Vec<u32>) -> (Link, Link) {
    let mut o = Link::new(me("owner", owner_support, true));
    let mut r = Link::new(me("reader", reader_support, false));
    let ho = o.open(); let hr = r.open();
    let (eo, _) = o.receive(hr); let (er, _) = r.receive(ho);
    assert!(matches!(eo[0], Event::Opened { .. }) && matches!(er[0], Event::Opened { .. }));
    (o, r)
}

/// take every frame from the owner's pump to the reader, in order, applying the ops to the replica; returns the bytes sent
fn deliver(frames: Vec<Frame>, reader: &mut Link, replica: &mut Replica) -> usize {
    let mut bytes = 0;
    for f in frames {
        bytes += f.encode().to_string().len();
        let (events, _) = reader.receive(f);
        for e in events { if let Event::Op(op) = e { replica.apply(&op); } }
    }
    bytes
}

/// pump until the owner has nothing more to send, the transport's queue empty each time (a fast reader)
fn pump_all(owner: &mut Owner, w: &World, link: &mut Link, now: f64) -> Vec<Frame> {
    let mut all = vec![];
    loop { let f = owner.pump(w, link, 0, now); if f.is_empty() { break; } all.extend(f); }
    all
}

fn sub_all(owner: &mut Owner, world: &World) { owner.sub(Target::Prefix("o::".into()), None, world); }

#[test]
fn a_replica_converges_to_the_owners_state_and_a_second_change_sends_only_what_changed() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default(); let mut replica = Replica::new(reader_limits());
    w.set("o::Lamp:a", "power", json!("on")); w.set("o::Lamp:b", "power", json!("off"));
    let mut owner = Owner::new(limits(), 2, 0.0);
    sub_all(&mut owner, &w);
    deliver(owner.pump(&w, &mut ol, 0, 0.0), &mut rl, &mut replica);
    assert_eq!(replica.get("o::Lamp:a").unwrap().props["power"], json!("on"));
    assert_eq!(replica.get("o::Lamp:b").unwrap().props["power"], json!("off"));
    w.set("o::Lamp:a", "power", json!("dim")); owner.changed("o::Lamp:a");
    let frames = owner.pump(&w, &mut ol, 0, 1.0);
    assert_eq!(frames.len(), 1, "one frame for the one entity that changed");
    deliver(frames, &mut rl, &mut replica);
    assert_eq!(replica.get("o::Lamp:a").unwrap().props["power"], json!("dim"));
    assert!(owner.pump(&w, &mut ol, 0, 2.0).is_empty(), "nothing changed: nothing is sent");
}

#[test]
fn an_entity_that_is_gone_is_told_gone_and_the_replica_forgets_it() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default(); let mut replica = Replica::new(reader_limits());
    w.set("o::Lamp:a", "power", json!("on"));
    let mut owner = Owner::new(limits(), 2, 0.0); sub_all(&mut owner, &w);
    deliver(owner.pump(&w, &mut ol, 0, 0.0), &mut rl, &mut replica);
    w.remove("o::Lamp:a"); owner.changed("o::Lamp:a");
    deliver(owner.pump(&w, &mut ol, 0, 1.0), &mut rl, &mut replica);
    assert!(replica.get("o::Lamp:a").is_none());
}

#[test]
fn a_subscription_to_an_id_that_does_not_exist_is_refused_as_gone_and_not_kept() {
    // one may subscribe only to what exists, or to an external getter (a reserved `#` id the owner computes): anything else is told gone at once, and a later birth is not pushed
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default(); let mut replica = Replica::new(reader_limits());
    let mut owner = Owner::new(limits(), 2, 0.0);
    owner.sub(Target::Id("o::Lamp:nope".into()), None, &w);
    owner.sub(Target::Id("o::#list:Lamp".into()), None, &w);
    owner.sub(Target::Id("o::#meta:Lamp:nope".into()), None, &w);   // the names of what does not exist: the owner publishes a meta only for what exists
    let mut gone = vec![];
    for f in owner.pump(&w, &mut ol, 0, 0.0) {
        let (events, _) = rl.receive(f);
        for e in events { if let Event::Op(op) = e { gone.extend(replica.apply(&op)); } }
    }
    assert!(gone.iter().any(|c| matches!(c, Change::Gone { eid } if eid == "o::Lamp:nope")), "told gone: {gone:?}");
    assert!(gone.iter().any(|c| matches!(c, Change::Gone { eid } if eid == "o::#meta:Lamp:nope")), "the meta of a missing entity is gone too: {gone:?}");
    assert!(!gone.iter().any(|c| matches!(c, Change::Gone { eid } if eid.starts_with("o::#list:"))), "a list is an external getter: it stays open");
    w.set("o::Lamp:nope", "power", json!("on")); owner.changed("o::Lamp:nope");
    deliver(owner.pump(&w, &mut ol, 0, 1.0), &mut rl, &mut replica);
    assert!(replica.get("o::Lamp:nope").is_none(), "the refused subscription was not kept");
}

#[test]
fn a_reconnect_replays_the_current_state_and_sends_only_what_differs_from_what_the_reader_has() {
    let mut w = World::default();
    w.set("o::Lamp:a", "power", json!("on")); w.set("o::Lamp:b", "power", json!("off")); w.set("o::Lamp:c", "power", json!("off"));
    // the first connection: the reader gets everything
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut replica = Replica::new(reader_limits());
    let mut owner = Owner::new(limits(), 2, 0.0); sub_all(&mut owner, &w);
    deliver(owner.pump(&w, &mut ol, 0, 0.0), &mut rl, &mut replica);
    let have = replica.have();
    // the link drops; while it is down b changes, c goes away and d appears
    w.set("o::Lamp:b", "power", json!("on")); w.remove("o::Lamp:c"); w.set("o::Lamp:d", "power", json!("on"));
    // a NEW link; the reader keeps its replica and says what it has (resync); the owner replays what differs
    let (mut ol2, mut rl2) = connect(vec![1, 2], vec![1, 2]);
    let mut owner2 = Owner::new(limits(), 2, 10.0); sub_all(&mut owner2, &w);
    owner2.resync(&have, &w);
    let frames = owner2.pump(&w, &mut ol2, 0, 10.0);
    let sent: Vec<String> = frames.iter().flat_map(|f| f.ops.iter()).filter_map(|o| if let Op::Val { id, .. } = o { Some(id.clone()) } else { None }).collect();
    assert!(!sent.contains(&"o::Lamp:a".to_string()), "a did not change: it is not sent again ({sent:?})");
    deliver(frames, &mut rl2, &mut replica);
    assert_eq!(replica.get("o::Lamp:b").unwrap().props["power"], json!("on"));
    assert_eq!(replica.get("o::Lamp:d").unwrap().props["power"], json!("on"));
    assert!(replica.get("o::Lamp:c").is_none(), "c went away while the link was down: the replay tells it");
    // a reader with nothing (a restart, or a changed epoch) gets all of it
    let mut fresh = Replica::new(reader_limits());
    let (mut ol3, mut rl3) = connect(vec![1, 2], vec![1, 2]);
    let mut owner3 = Owner::new(limits(), 2, 20.0); sub_all(&mut owner3, &w); owner3.resync(&BTreeMap::new(), &w);
    deliver(owner3.pump(&w, &mut ol3, 0, 20.0), &mut rl3, &mut fresh);
    assert_eq!(fresh.get("o::Lamp:a").unwrap().props["power"], json!("on"));
    assert_eq!(fresh.get("o::Lamp:d").unwrap().props["power"], json!("on"));
    assert!(fresh.get("o::Lamp:c").is_none());
}

#[test]
fn a_slow_reader_costs_the_owner_one_value_per_key_and_the_queue_stays_under_its_bound() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default(); let mut replica = Replica::new(reader_limits());
    let lim = OwnerLimits { queue_bytes: 4_096, window: 1_000_000, stall_s: 60.0, frame_limit: 2_000 };
    let mut owner = Owner::new(lim, 2, 0.0);
    owner.sub(Target::Prefix("o::".into()), None, &w);
    let (mut queued, mut max_queued, mut frames_sent) = (0usize, 0usize, 0usize);
    let mut in_flight: Vec<Frame> = vec![];
    // 10,000 changes of a 200-byte value over 300 keys; the reader takes ONE frame per 50 changes
    for i in 0..10_000u32 {
        let key = format!("o::K:{}", i % 300);
        w.set(&key, "v", json!(format!("{i:0>200}"))); owner.changed(&key);
        let frames = owner.pump(&w, &mut ol, queued, i as f64 * 0.001);
        for f in frames { queued += f.encode().to_string().len(); frames_sent += 1; in_flight.push(f); }
        max_queued = max_queued.max(queued);
        if i % 50 == 0 && !in_flight.is_empty() { let f = in_flight.remove(0); queued -= f.encode().to_string().len(); deliver(vec![f], &mut rl, &mut replica); }
    }
    // the reader catches up: the owner goes on pumping while the reader drains
    for k in 0..100_000 {
        if in_flight.is_empty() { let fs = owner.pump(&w, &mut ol, queued, 20.0 + k as f64); if fs.is_empty() { break; } for f in fs { queued += f.encode().to_string().len(); frames_sent += 1; in_flight.push(f); } }
        let f = in_flight.remove(0); queued -= f.encode().to_string().len(); deliver(vec![f], &mut rl, &mut replica);
    }
    assert!(max_queued <= 4_096 + 2_000, "the queue stayed under the bound plus one frame: {max_queued}");
    assert!(frames_sent < 5_000, "changes of the same key were coalesced: {frames_sent} frames for 10,000 changes");
    for k in 0..300 { let key = format!("o::K:{k}"); assert_eq!(replica.get(&key).unwrap().props["v"], w.ents[&key].1["v"], "{key}: the final value was delivered"); }
}

#[test]
fn the_window_of_unacknowledged_frames_holds_the_owner_until_the_reader_acknowledges() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default(); let mut replica = Replica::new(reader_limits());
    for i in 0..10 { w.set(&format!("o::K:{i}"), "v", json!(i)); }
    let mut owner = Owner::new(OwnerLimits { queue_bytes: 1_000_000, window: 3, stall_s: 60.0, frame_limit: 2_000 }, 2, 0.0);
    sub_all(&mut owner, &w);
    let _ = ol.receive(rl.ack_frame().unwrap());   // the reader took the owner's hello: nothing is outstanding yet
    let first = owner.pump(&w, &mut ol, 0, 0.0);
    assert_eq!(first.len(), 3, "three frames in flight, no more");
    assert!(owner.pump(&w, &mut ol, 0, 1.0).is_empty(), "the window is full");
    deliver(first, &mut rl, &mut replica);
    let ack = rl.ack_frame().unwrap();            // the reader says what it took
    let (_, _) = ol.receive(ack);
    assert!(!owner.pump(&w, &mut ol, 0, 2.0).is_empty(), "the reader acknowledged: the owner goes on");
}

#[test]
fn a_reader_that_does_not_acknowledge_for_the_stall_time_is_dropped_as_overloaded_on_an_injected_clock() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default(); let mut replica = Replica::new(reader_limits());
    w.set("o::K:1", "v", json!(1));
    let mut owner = Owner::new(limits(), 2, 0.0); sub_all(&mut owner, &w);
    deliver(owner.pump(&w, &mut ol, 0, 0.0), &mut rl, &mut replica);
    assert!(owner.check_stall(&mut ol, 59.9).is_none(), "59.9 s: not yet");
    let bye = owner.check_stall(&mut ol, 60.0).expect("60 s with no acknowledgement");
    assert!(matches!(&bye.ops[0], Op::Bye { why } if why == "overloaded"), "{:?}", bye.ops);
    // an acknowledgement resets the clock
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut owner = Owner::new(limits(), 2, 0.0); sub_all(&mut owner, &w);
    deliver(owner.pump(&w, &mut ol, 0, 0.0), &mut rl, &mut replica);
    let _ = ol.receive(rl.ack_frame().unwrap());
    assert!(owner.check_stall(&mut ol, 30.0).is_none());
    assert!(owner.check_stall(&mut ol, 1_000.0).is_none(), "everything is acknowledged: nothing is outstanding, so nothing stalls");
    w.set("o::K:1", "v", json!(2)); owner.changed("o::K:1");
    deliver(owner.pump(&w, &mut ol, 0, 1_000.0), &mut rl, &mut replica);
    assert!(owner.check_stall(&mut ol, 1_059.0).is_none(), "the clock runs from the frame that is outstanding, not from the start");
    assert!(owner.check_stall(&mut ol, 1_060.0).is_some());
}

#[test]
fn acknowledgements_of_empty_frames_do_not_hide_unacknowledged_data() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default();
    let mut owner = Owner::new(OwnerLimits { window: 1, ..limits() }, 2, 0.0);
    let _ = ol.receive(rl.ack_frame().unwrap());
    assert!(owner.check_stall(&mut ol, 0.0).is_none());
    let empty1 = ol.ack_frame().unwrap();
    let empty2 = ol.ack_frame().unwrap();
    assert_eq!((empty1.n, empty2.n), (2, 3));
    assert!(rl.receive(empty1).0.is_empty());
    let partial_ack = rl.ack_frame().unwrap();
    assert_eq!(partial_ack.ack, 2);
    assert!(rl.receive(empty2).0.is_empty());
    w.set("o::K:1", "v", json!(1));
    sub_all(&mut owner, &w);
    let data = owner.pump(&w, &mut ol, 0, 100.0);
    assert_eq!(data.len(), 1);
    assert_eq!(data[0].n, 4);
    assert!(ol.receive(partial_ack).0.is_empty());
    assert!(owner.check_stall(&mut ol, 159.0).is_none());
    assert!(owner.check_stall(&mut ol, 160.0).is_some());
}

#[test]
fn cumulative_ack_across_empty_frames_releases_only_covered_data() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default();
    w.set("o::K:1", "v", json!(1)); w.set("o::K:2", "v", json!(2));
    let mut owner = Owner::new(OwnerLimits { window: 1, ..limits() }, 2, 0.0);
    let _ = ol.receive(rl.ack_frame().unwrap());
    sub_all(&mut owner, &w);
    let first = owner.pump(&w, &mut ol, 0, 0.0);
    assert_eq!(first.len(), 1);
    assert!(owner.pump(&w, &mut ol, 0, 1.0).is_empty());
    let empty = ol.ack_frame().unwrap();
    assert_eq!(empty.n, first[0].n + 1);
    let mut replica = Replica::new(reader_limits());
    deliver(first, &mut rl, &mut replica);
    assert!(rl.receive(empty).0.is_empty());
    let ack = rl.ack_frame().unwrap();
    assert_eq!(ack.ack, 3);
    assert!(ol.receive(ack).0.is_empty());
    assert_eq!(ol.peer_acked(), 3);
    let second = owner.pump(&w, &mut ol, 0, 2.0);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].n, 4);
    deliver(second, &mut rl, &mut replica);
    assert_eq!(replica.get("o::K:2").unwrap().props["v"], json!(2));
}

#[test]
fn a_value_larger_than_a_frame_is_chunked_by_the_owner_and_reassembled_whole_by_the_replica() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default(); let mut replica = Replica::new(reader_limits());
    let big = "x".repeat(10_000);
    w.set("o::Doc:1", "text", json!(big)); w.set("o::Doc:1", "title", json!("t"));
    let mut owner = Owner::new(limits(), 2, 0.0); sub_all(&mut owner, &w);
    let frames = pump_all(&mut owner, &w, &mut ol, 0.0);
    assert!(frames.len() > 5, "several frames carried it: {}", frames.len());
    assert!(frames.iter().all(|f| f.encode().to_string().len() <= 2_000), "every frame fits the frame limit");
    assert!(frames.iter().any(|f| f.ops.iter().any(|o| matches!(o, Op::Chunk { .. }))));
    deliver(frames, &mut rl, &mut replica);
    let e = replica.get("o::Doc:1").unwrap();
    assert_eq!(e.props["text"], json!(big), "the peer sees the value whole");
    assert_eq!(e.props["title"], json!("t"));
}

#[test]
fn a_value_that_would_not_fit_the_reassembly_bound_is_refused_not_buffered() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1, 2]);
    let mut w = World::default(); let mut replica = Replica::new(ReaderLimits { reassembly_bytes: 3_000 });
    w.set("o::Doc:1", "text", json!("y".repeat(10_000)));
    let mut owner = Owner::new(limits(), 2, 0.0); sub_all(&mut owner, &w);
    let frames = pump_all(&mut owner, &w, &mut ol, 0.0);
    let mut changes = vec![];
    for f in frames { let (events, _) = rl.receive(f); for e in events { if let Event::Op(op) = e { changes.extend(replica.apply(&op)); } } }
    assert!(changes.iter().any(|c| matches!(c, Change::Refused { eid, why } if eid == "o::Doc:1" && why.contains("larger than the limit"))), "{changes:?}");
    assert!(replica.get("o::Doc:1").map(|e| !e.props.contains_key("text")).unwrap_or(true), "the half value is not applied");
    assert_eq!(replica.partial_bytes(), 0, "and nothing stays buffered");
}

#[test]
fn half_received_chunks_are_dropped_on_a_resync_and_a_newer_generation_replaces_an_older_one() {
    let mut replica = Replica::new(reader_limits());
    let chunk = |gen: u64, part: u32, of: u32, data: &str| Op::Chunk { id: "o::Doc:1".into(), r: 1.0, prop: "text".into(), gen, part, of, data: data.into() };
    replica.apply(&chunk(1, 0, 3, "\"ab"));
    assert!(replica.partial_bytes() > 0);
    replica.resync();
    assert_eq!(replica.partial_bytes(), 0, "a resync drops what was half received");
    replica.apply(&chunk(1, 1, 3, "cd"));      // the rest of a dropped value: nothing to join
    assert!(replica.get("o::Doc:1").is_none());
    // generation 2 replaces generation 1 still in flight
    replica.apply(&chunk(1, 0, 2, "\"old"));
    replica.apply(&chunk(2, 0, 2, "\"new"));
    let c = replica.apply(&chunk(2, 1, 2, "\""));
    assert!(c.iter().any(|c| matches!(c, Change::Value { .. })), "{c:?}");
    assert_eq!(replica.get("o::Doc:1").unwrap().props["text"], json!("new"));
    let c = replica.apply(&chunk(1, 1, 2, "x\""));    // a late piece of the old generation changes nothing
    assert!(c.is_empty());
    assert_eq!(replica.get("o::Doc:1").unwrap().props["text"], json!("new"));
}

#[test]
fn an_unsub_frees_the_replica_of_what_it_names() {
    let mut replica = Replica::new(reader_limits());
    replica.apply(&Op::Val { id: "o::Lamp:a".into(), r: 1.0, rid: None, body: ValBody::Props(json!({"power": "on"})) });
    replica.apply(&Op::Val { id: "o::Lamp:b".into(), r: 2.0, rid: None, body: ValBody::Props(json!({"power": "on"})) });
    replica.apply(&Op::Val { id: "p::Other:1".into(), r: 3.0, rid: None, body: ValBody::Props(json!({"x": 1})) });
    replica.unsub(&Target::Id("o::Lamp:a".into()));
    assert!(replica.get("o::Lamp:a").is_none() && replica.get("o::Lamp:b").is_some());
    replica.unsub(&Target::Prefix("o::".into()));
    assert!(replica.get("o::Lamp:b").is_none() && replica.get("p::Other:1").is_some(), "only what the prefix names");
}

#[test]
fn a_v1_peer_against_a_v2_owner_settles_on_version_1_and_gets_plain_vals_and_no_chunks() {
    let (mut ol, mut rl) = connect(vec![1, 2], vec![1]);
    let mut w = World::default(); let mut replica = Replica::new(reader_limits());
    w.set("o::Doc:1", "title", json!("t")); w.set("o::Doc:1", "text", json!("z".repeat(10_000)));
    let mut owner = Owner::new(limits(), 1, 0.0);        // the version the link agreed
    sub_all(&mut owner, &w);
    let frames = owner.pump(&w, &mut ol, 0, 0.0);
    assert!(frames.iter().all(|f| f.v == 1), "frames in the version the link speaks");
    assert!(!frames.iter().any(|f| f.ops.iter().any(|o| matches!(o, Op::Chunk { .. }))), "version 1 does not know chunks");
    deliver(frames, &mut rl, &mut replica);
    assert_eq!(replica.get("o::Doc:1").unwrap().props["title"], json!("t"));
    assert!(!replica.get("o::Doc:1").unwrap().props.contains_key("text"), "a value over the frame limit is refused on version 1");
}
