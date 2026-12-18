//! graphlink-anthropic speaks protocol v2 (docs/events-v2.md, "peers") when its owner gives it the four numbers (`--queue-bytes --window --stall-s --reassembly-bytes`), and version 1 as before when not:
//! against a v1 seat it falls back to the cell table, against a v2 seat it publishes coalesced `val` events for what the seat subscribed to and makes no cell, it owes the seat an ack, and a seat
//! that stops acknowledging ends the loop as `overloaded`. The test plays the seat over the real rings (no tests/common: the seat here may make no cell table, as a v2 seat will).
use graphlink_anthropic::peer::{Numbers, Peer};
use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::{Op, Target};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{ReaderLimits, Replica};
use graphlink_core::transport::Transport;
use graphlink_shm::cells::{Cells, CellsReader};
use graphlink_shm::v2::V2Params;
use graphlink_shm::{remove_region, Shm};
use serde_json::{json, Map, Value as J};
use std::collections::BTreeMap;

const NUMBERS: Numbers = Numbers { slots: 128, key_cap: 128, val_cap: 4096, epoch: 1, spins: 1_000_000, depth: 32 };
const NS: &str = "anthropic";
fn params() -> V2Params { V2Params { queue_bytes: 8_192, window: 1_000, stall_s: 60.0, reassembly_bytes: 1_000_000 } }
fn key(eid: &str, prop: &str) -> String { format!("{eid}\u{1}{prop}") }

struct Seat { name: String, ctl: Shm, _table: Option<Cells>, link: Link, replica: Replica }
impl Seat {
    /// the seat makes the rings (and, when `table`, its cell table) and speaks first, as the seat's driver does
    fn start(tag: &str, support: Vec<u32>, table: bool) -> Seat {
        let name = format!("v2{}{}{}", std::process::id() % 100000, "a", tag);
        for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
        let t = if table { Some(Cells::create(format!("/gl-{name}-sc"), 128, 128, 4096, 1).unwrap()) } else { None };
        let mut link = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support, initiator: true });
        ctl.send(&link.open()).unwrap();
        Seat { name, ctl, _table: t, link, replica: Replica::new(ReaderLimits { reassembly_bytes: 1_000_000 }) }
    }
    fn peer(&self, v2: Option<V2Params>) -> Peer { Peer::attach_with(&self.name, NS, &NUMBERS, v2).expect("the peer attaches") }
    /// the seat takes what the peer sent: (frames, frames with ops, ops)
    fn take(&mut self) -> (usize, usize, usize) {
        let (mut frames, mut with_ops, mut ops) = (0, 0, 0);
        while let Some(f) = self.ctl.recv().unwrap() {
            frames += 1; if !f.ops.is_empty() { with_ops += 1; } ops += f.ops.len();
            let (evs, reply) = self.link.receive(f);
            if let Some(r) = reply { self.ctl.send(&r).unwrap(); }
            for e in evs { if let Event::Op(op) = e { self.replica.apply(&op); } }
        }
        (frames, with_ops, ops)
    }
    fn say(&mut self, ops: Vec<Op>) { let f = self.link.send(ops).unwrap(); self.ctl.send(&f).unwrap(); }
    fn sub(&mut self, prefix: &str) { self.say(vec![Op::Sub { target: Target::Prefix(prefix.into()), props: None, limit: None }]); }
}
impl Drop for Seat { fn drop(&mut self) { for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{}-{r}", self.name)); } } }

/// poll the peer until it has opened the link (the seat took its hello)
fn open(seat: &mut Seat, peer: &mut Peer) {
    for _ in 0..50 { peer.poll().unwrap(); seat.take(); if peer.is_open() && seat.link.is_open() { return; } }
    panic!("the link did not open");
}

#[test]
fn without_the_four_numbers_the_peer_speaks_version_1_even_to_a_seat_that_speaks_2() {
    let mut seat = Seat::start("a", vec![1, 2], true);
    let mut peer = seat.peer(None);
    open(&mut seat, &mut peer);
    assert_eq!((peer.version(), seat.link.version(), peer.speaks_v2()), (1, 1, false), "the peer offered only 1");
}

#[test]
fn a_v2_capable_peer_falls_back_to_the_cell_table_against_a_seat_that_speaks_only_1() {
    let mut seat = Seat::start("b", vec![1], true);
    let mut peer = seat.peer(Some(params()));
    open(&mut seat, &mut peer);
    assert_eq!((peer.version(), peer.speaks_v2()), (1, false));
    peer.publish("anthropic::Reply:1", "n", &json!(7)).unwrap();
    let r = CellsReader::attach(format!("/gl-{}-pc", seat.name)).unwrap();
    assert_eq!(r.get(&key("anthropic::Reply:1", "n"), 1_000_000, 32).unwrap().expect("the cell").value, json!(7), "version 1 still writes cells");
}

#[test]
fn against_a_v2_seat_with_no_cell_table_it_publishes_events_for_what_it_exports_and_writes_no_cell() {
    let mut seat = Seat::start("c", vec![1, 2], false);
    let mut peer = seat.peer(Some(params()));
    open(&mut seat, &mut peer);
    assert_eq!((peer.version(), peer.speaks_v2()), (2, true));
    seat.sub("anthropic::");
    peer.poll().unwrap();
    peer.publish("anthropic::Reply:1", "n", &json!(7)).unwrap();
    peer.publish("anthropic::Other:1", "n", &json!(8)).unwrap();
    peer.poll().unwrap(); seat.take();
    assert_eq!(seat.replica.get("anthropic::Reply:1").unwrap().props["n"], json!(7), "the event arrived");
    let r = CellsReader::attach(format!("/gl-{}-pc", seat.name)).unwrap();
    assert!(r.get(&key("anthropic::Reply:1", "n"), 1_000_000, 32).unwrap().is_none(), "and no cell was written");
    peer.retire("anthropic::Reply:1").unwrap();

    peer.poll().unwrap(); seat.take();
    assert!(seat.replica.get("anthropic::Reply:1").is_none(), "gone reached the seat");
}

#[test]
fn a_burst_of_changes_to_one_entity_is_one_event_pushed_with_no_subscription() {
    let mut seat = Seat::start("d", vec![1, 2], false);
    let mut peer = seat.peer(Some(params()));
    open(&mut seat, &mut peer);
    for i in 0..500 { peer.publish("anthropic::Reply:1", "n", &json!(i)).unwrap(); }
    peer.poll().unwrap();
    let (_, _, ops) = seat.take();
    assert_eq!(ops, 2, "500 changes of one entity went as one val and the end of its round, with no subscription");
    assert_eq!(seat.replica.get("anthropic::Reply:1").unwrap().props["n"], json!(499));
}

#[test]
fn a_v2_peer_sends_no_subscription_the_seat_pushes_what_it_exports() {
    let mut seat = Seat::start("nosub", vec![1, 2], false);
    let mut peer = seat.peer(Some(params()));
    open(&mut seat, &mut peer);
    peer.subscribe(graphlink_core::frame::Target::Prefix("membrane::".into()), None).unwrap();
    peer.poll().unwrap();
    assert_eq!(seat.take().2, 0, "no `sub` went to the seat on a v2 link");
}

#[test]
fn a_seat_that_stops_acknowledging_ends_the_loop_as_overloaded() {
    let mut seat = Seat::start("e", vec![1, 2], false);
    let mut peer = seat.peer(Some(V2Params { stall_s: 0.05, ..params() }));
    open(&mut seat, &mut peer);
    seat.sub("anthropic::");
    peer.poll().unwrap();
    peer.publish("anthropic::Reply:1", "n", &json!(1)).unwrap();
    peer.poll().unwrap();                       // a frame is out and the seat takes nothing
    std::thread::sleep(std::time::Duration::from_millis(150));
    let e = peer.poll().unwrap_err();
    assert!(e.contains("overloaded"), "{e}");
}

#[test]
fn the_four_options_are_all_or_none_and_a_missing_one_is_named() {
    let base = "--peer p --ns anthropic --curl-bin curl --base-url http://127.0.0.1:1 --model m --max-tokens 100 --anthropic-version 2023-06-01 --key-env K --slots 64 --key-cap 128 --val-cap 4096 --epoch 1 --spins 1000 --depth 32 --nap-ms 5 --term-wait-ms 3000";
    let args = |s: &str| -> Vec<String> { s.split_whitespace().map(String::from).collect() };
    assert!(graphlink_anthropic::cli::parse(&args(base)).unwrap().v2.is_none(), "none given: version 1 only");
    let all = "--queue-bytes 4096 --window 64 --stall-s 60 --reassembly-bytes 100000";
    let p = graphlink_anthropic::cli::parse(&args(&format!("{base} {all}"))).unwrap().v2.unwrap();
    assert_eq!((p.queue_bytes, p.window, p.stall_s, p.reassembly_bytes), (4096, 64, 60.0, 100_000));
    for missing in graphlink_shm::v2::OPTIONS {
        let mut parts: Vec<&str> = all.split_whitespace().collect();
        let i = parts.iter().position(|a| *a == missing).unwrap();
        parts.drain(i..i + 2);
        let e = graphlink_anthropic::cli::parse(&args(&format!("{base} {}", parts.join(" ")))).unwrap_err();
        assert!(e.contains(missing), "the error names {missing}: {e}");
    }
}

#[derive(Default)]
struct World { ents: BTreeMap<String, (f64, Map<String, J>)> }
impl State for World {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> { self.ents.get(eid).cloned() }
    fn is_exported(&self, _eid: &str) -> bool { true }
    fn exported_ids(&self) -> Vec<String> { self.ents.keys().cloned().collect() }
}

#[test]
fn what_the_seat_sends_is_read_from_the_replica_and_the_peer_acknowledges_it() {
    let mut seat = Seat::start("f", vec![1, 2], false);
    let mut peer = seat.peer(Some(params()));
    open(&mut seat, &mut peer);
    let mut w = World::default();
    let mut m = Map::new(); m.insert("server".into(), json!("x")); m.insert("n".into(), json!(3));
    w.ents.insert("membrane::Req:1".into(), (1.0, m));
    let mut owner = Owner::new(OwnerLimits { queue_bytes: 8_192, window: 1_000, stall_s: 60.0, frame_limit: seat.ctl.frame_limit() }, 2, 0.0);
    owner.join(&w);
    for f in owner.pump(&w, &mut seat.link, 0, 0.0) { seat.ctl.send(&f).unwrap(); }
    assert!(seat.link.unacked() > 0);
    peer.poll().unwrap();
    assert_eq!(peer.read("membrane::Req:1", "server").unwrap(), Some(json!("x")));
    assert_eq!(peer.scan("membrane::Req:").unwrap().len(), 2);
    assert_eq!(peer.read("membrane::Req:1", "nope").unwrap(), None);
    seat.take();
    assert_eq!(seat.link.unacked(), 0, "the peer acknowledged the frames it took, with nothing to say");
}

