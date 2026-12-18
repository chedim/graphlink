//! A peer's side of protocol v2 (docs/events-v2.md, "peers"): what a peer owns is published to the seat as coalesced `val` events, bounded by the owner's numbers and only for what the seat
//! subscribed to; what the seat sends is read from a replica; an ack is owed for frames taken even when there is nothing to say; a seat that stops acknowledging is dropped as `overloaded`
//! after `stall_s` on a clock the test gives. Over real rings; no sleeps, no real clock.
use std::collections::BTreeMap;

use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::Op;
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{ReaderLimits, Replica};
use graphlink_core::transport::Transport;
use graphlink_shm::v2::{Side, V2Params, OPTIONS};
use graphlink_shm::Shm;
use serde_json::{json, Map, Value as J};

fn me(ns: &str, initiator: bool) -> Me { Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support: vec![1, 2], initiator } }
fn params() -> V2Params { V2Params { queue_bytes: 4_096, window: 1_000, stall_s: 60.0, reassembly_bytes: 1_000_000 } }

/// the seat's end (creator of the rings, with its own link) and the peer's end, hellos exchanged
struct Rig { seat_ring: Shm, seat: Link, peer_ring: Shm, peer: Link, replica: Replica }
fn rig(tag: &str) -> Rig {
    let name = format!("/gl-side-{tag}-{}", std::process::id());
    let mut seat_ring = Shm::create(&name, 8_192).unwrap();
    let mut peer_ring = Shm::attach(&name).unwrap();
    let (mut seat, mut peer) = (Link::new(me("membrane", true)), Link::new(me("p", false)));
    seat_ring.send(&seat.open()).unwrap(); peer_ring.send(&peer.open()).unwrap();
    for _ in 0..4 {
        while let Some(f) = peer_ring.recv().unwrap() { peer.receive(f); }
        while let Some(f) = seat_ring.recv().unwrap() { seat.receive(f); }
    }
    assert!(seat.is_open() && peer.is_open() && peer.version() == 2);
    Rig { seat_ring, seat, peer_ring, peer, replica: Replica::new(ReaderLimits { reassembly_bytes: 1_000_000 }) }
}
impl Rig {
    fn seat_says(&mut self, ops: Vec<Op>) { let f = self.seat.send(ops).unwrap(); self.seat_ring.send(&f).unwrap(); }
    /// the peer takes what the seat sent (events into the side), then drives
    fn peer_turn(&mut self, side: &mut Side, now: f64) -> Result<usize, String> {
        let mut took = false;
        while let Some(f) = self.peer_ring.recv().unwrap() {
            let (evs, _) = self.peer.receive(f);
            for e in evs { took = true; if let Event::Op(op) = e { side.on_op(&op); } }
        }
        side.drive(&mut self.peer_ring, &mut self.peer, now, took)?;
        Ok(0)
    }
    /// the seat takes what the peer sent; returns the number of frames and how many carried ops
    fn seat_takes(&mut self) -> (usize, usize, usize) {
        let (mut frames, mut with_ops, mut ops) = (0, 0, 0);
        while let Some(f) = self.seat_ring.recv().unwrap() {
            frames += 1; if !f.ops.is_empty() { with_ops += 1; } ops += f.ops.len();
            let (evs, _) = self.seat.receive(f);
            for e in evs { if let Event::Op(op) = e { self.replica.apply(&op); } }
        }
        (frames, with_ops, ops)
    }
}

fn pack() -> graphlink_core::pack::Header { graphlink_core::pack::parse_header("PACK p 1\nNS p\nEXPORT Doc\nEXPORT A\n").unwrap() }

#[test]
fn only_the_classes_the_pack_exports_are_shown() {
    let mut r = rig("exports");
    let mut side = Side::new(params(), r.peer_ring.frame_limit(), 2, 0.0, pack());
    r.seat_says(vec![]);
    r.peer_turn(&mut side, 0.0).unwrap();
    side.publish("p::Doc:1", "n", &json!(1));
    side.publish("p::Secret:1", "n", &json!(2));
    r.peer_turn(&mut side, 0.1).unwrap();
    r.seat_takes();
    assert_eq!(r.replica.get("p::Doc:1").unwrap().props["n"], json!(1));
    assert!(r.replica.get("p::Secret:1").is_none(), "a class the pack does not export is not shown");
}

#[test]
fn what_the_peer_publishes_goes_as_events_and_a_burst_of_changes_is_coalesced() {
    let mut r = rig("burst");
    let mut side = Side::new(params(), r.peer_ring.frame_limit(), 2, 0.0, pack());
    r.seat_says(vec![]);
    r.peer_turn(&mut side, 0.0).unwrap();
    for i in 0..1_000 { side.publish("p::Doc:1", "n", &json!(i)); side.publish("p::Doc:2", "n", &json!(i)); }
    r.peer_turn(&mut side, 0.1).unwrap();
    let (frames, with_ops, _) = r.seat_takes();
    assert_eq!(r.replica.get("p::Doc:1").unwrap().props["n"], json!(999), "the latest value arrived");
    assert_eq!(r.replica.get("p::Doc:2").unwrap().props["n"], json!(999));
    assert!(with_ops <= 4, "2,000 changes of 2 entities went as at most a few frames, not one each: {with_ops} of {frames}");
}

#[test]
fn what_the_peer_publishes_is_pushed_with_no_subscription() {
    let mut r = rig("nosub");
    let mut side = Side::new(params(), r.peer_ring.frame_limit(), 2, 0.0, pack());
    side.publish("p::Doc:1", "n", &json!(1));
    r.peer_turn(&mut side, 0.0).unwrap();
    r.seat_takes();
    assert_eq!(r.replica.get("p::Doc:1").unwrap().props["n"], json!(1), "the seat never subscribed");
}

#[test]
fn a_retired_entity_is_told_gone_and_forgotten() {
    let mut r = rig("gone");
    let mut side = Side::new(params(), r.peer_ring.frame_limit(), 2, 0.0, pack());
    r.seat_says(vec![]);
    side.publish("p::Doc:1", "n", &json!(1));
    r.peer_turn(&mut side, 0.0).unwrap(); r.seat_takes();
    assert!(r.replica.get("p::Doc:1").is_some());
    side.retire("p::Doc:1");
    assert!(side.nodes().is_empty());
    r.peer_turn(&mut side, 0.1).unwrap(); r.seat_takes();
    assert!(r.replica.get("p::Doc:1").is_none(), "gone reached the seat's replica");
}

#[derive(Default)]
struct World { ents: BTreeMap<String, (f64, Map<String, J>)>, rev: f64 }
impl State for World {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> { self.ents.get(eid).cloned() }
    fn is_exported(&self, _eid: &str) -> bool { true }
    fn exported_ids(&self) -> Vec<String> { self.ents.keys().cloned().collect() }
}

#[test]
fn what_the_seat_sends_is_read_from_the_replica_and_an_ack_is_sent_with_nothing_to_say() {
    let mut r = rig("read");
    let mut side = Side::new(params(), r.peer_ring.frame_limit(), 2, 0.0, pack());
    let mut w = World::default();
    w.rev += 1.0; let mut m = Map::new(); m.insert("text".into(), json!("hello")); m.insert("sent_by".into(), json!("a")); w.ents.insert("membrane::Chat:1".into(), (w.rev, m));
    let mut owner = Owner::new(OwnerLimits { queue_bytes: 4_096, window: 1_000, stall_s: 60.0, frame_limit: r.seat_ring.frame_limit() }, 2, 0.0);
    owner.join(&w);
    for f in owner.pump(&w, &mut r.seat, 0, 0.0) { r.seat_ring.send(&f).unwrap(); }
    assert!(r.seat.unacked() > 0);
    r.peer_turn(&mut side, 0.0).unwrap();
    assert_eq!(side.read("membrane::Chat:1", "text"), Some(json!("hello")));
    assert_eq!(side.scan("membrane::Chat:"), vec![("membrane::Chat:1".to_string(), "sent_by".to_string(), json!("a")), ("membrane::Chat:1".to_string(), "text".to_string(), json!("hello"))]);
    assert_eq!(side.read("membrane::Chat:1", "nope"), None);
    r.seat_takes();
    assert_eq!(r.seat.unacked(), 0, "the peer acknowledged the frames with a frame that carries no ops, though it had nothing to say");
}

#[test]
fn unknown_only_frame_is_acknowledged_without_an_event_or_ack_loop() {
    let mut r = rig("unknown");
    let mut side = Side::new(params(), r.peer_ring.frame_limit(), 2, 0.0, pack());
    r.seat_says(vec![Op::Unknown(json!({"op": "future"}))]);
    r.peer_turn(&mut side, 0.0).unwrap();
    assert_eq!(r.seat_takes(), (1, 0, 0));
    assert_eq!(r.seat.outstanding(), 0);
    r.seat_says(vec![]);
    r.peer_turn(&mut side, 1.0).unwrap();
    assert_eq!(r.seat_takes(), (0, 0, 0));
}

#[test]
fn ack_only_idle_then_published_data_works_with_small_and_normal_windows() {
    for window in [1, 64] {
        let mut r = rig(&format!("idle{window}"));
        let mut side = Side::new(V2Params { window, stall_s: 5.0, ..params() }, r.peer_ring.frame_limit(), 2, 0.0, pack());
        r.seat_says(vec![]);
        r.peer_turn(&mut side, 0.0).unwrap();
        assert_eq!(r.seat_takes(), (1, 0, 0));
        r.peer_turn(&mut side, 10.0).unwrap();
        assert_eq!(r.seat_takes(), (0, 0, 0));
        side.publish("p::Doc:1", "n", &json!(1));
        r.peer_turn(&mut side, 11.0).unwrap();
        assert_eq!(r.seat_takes(), (1, 1, 2), "the val and the end of its round");
        assert_eq!(r.replica.get("p::Doc:1").unwrap().props["n"], json!(1));
        r.seat_says(vec![]);
        r.peer_turn(&mut side, 12.0).unwrap();
        assert_eq!(r.seat_takes(), (0, 0, 0));
        r.peer_turn(&mut side, 20.0).unwrap();
        assert_eq!(r.seat_takes(), (0, 0, 0));
    }
}

#[test]
fn a_seat_that_stops_acknowledging_is_dropped_as_overloaded_after_stall_s() {
    let mut r = rig("stall");
    let mut side = Side::new(V2Params { stall_s: 5.0, ..params() }, r.peer_ring.frame_limit(), 2, 0.0, pack());
    r.seat_says(vec![]);
    r.peer_turn(&mut side, 0.0).unwrap();
    side.publish("p::Doc:1", "n", &json!(1));
    r.peer_turn(&mut side, 1.0).unwrap();          // a frame is out and the seat never takes it
    assert!(r.peer.unacked() > 0);
    assert!(r.peer_turn(&mut side, 3.0).is_ok(), "3 s of silence is not a stall");
    let e = r.peer_turn(&mut side, 7.0).unwrap_err();
    assert!(e.contains("overloaded"), "{e}");
    let mut said_bye = false;
    while let Some(f) = r.seat_ring.recv().unwrap() { let (evs, _) = r.seat.receive(f); said_bye |= evs.iter().any(|e| matches!(e, Event::Closed { why } if why == "overloaded")); }
    assert!(said_bye, "the seat was told bye: overloaded");
}

#[test]
fn the_four_numbers_are_all_or_none_and_a_missing_one_is_named() {
    let get = |kv: Vec<(&'static str, &'static str)>| move |k: &str| kv.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
    assert_eq!(V2Params::parse(&get(vec![])).unwrap(), None, "none given: v1 only");
    let all = vec![("--queue-bytes", "4096"), ("--window", "64"), ("--stall-s", "60"), ("--reassembly-bytes", "100000")];
    let p = V2Params::parse(&get(all.clone())).unwrap().unwrap();
    assert_eq!((p.queue_bytes, p.window, p.stall_s, p.reassembly_bytes), (4096, 64, 60.0, 100_000));
    for missing in OPTIONS {
        let some: Vec<_> = all.iter().filter(|(n, _)| *n != missing).cloned().collect();
        let e = V2Params::parse(&get(some)).unwrap_err();
        assert!(e.contains(missing), "the error names {missing}: {e}");
    }
    let e = V2Params::parse(&get(vec![("--queue-bytes", "x"), ("--window", "64"), ("--stall-s", "60"), ("--reassembly-bytes", "1")])).unwrap_err();
    assert!(e.contains("--queue-bytes"), "{e}");
}

#[test]
fn a_resync_from_the_seat_sends_only_what_differs() {
    let mut r = rig("resync");
    let mut side = Side::new(params(), r.peer_ring.frame_limit(), 2, 0.0, pack());
    side.publish("p::A:1", "n", &json!(1)); side.publish("p::A:2", "n", &json!(2));
    r.seat_says(vec![]);
    r.peer_turn(&mut side, 0.0).unwrap(); r.seat_takes();
    let have = r.replica.have();
    assert_eq!(have.len(), 2);
    side.publish("p::A:2", "n", &json!(22));       // changes while the seat is away: not driven yet
    r.seat_says(vec![Op::Resync { have }]);
    r.peer_turn(&mut side, 0.2).unwrap();
    let (_, _, ops) = r.seat_takes();
    assert_eq!(r.replica.get("p::A:2").unwrap().props["n"], json!(22), "the entity that changed was sent again");
    assert_eq!(ops, 2, "and only that one (its val and the end of its round): the entity the seat already had was not sent");
}
