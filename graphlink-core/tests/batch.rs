//! The writes a seat forwards, one or a batch of one setter run: what a peer's `apply` sees, and the one verdict.
use graphlink_core::batch::{writes, Writes};
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use serde_json::{json, Value as J};

#[derive(Default)]
struct Peer { seen: Vec<(String, String, J)>, discarded: Vec<String>, refuse_prop: Option<&'static str>, made: Vec<&'static str> }
fn made(p: &Peer, id: &str) -> bool { p.made.contains(&id) }
fn apply(p: &mut Peer, id: &str, prop: &str, v: &J) -> Option<String> {
    if p.refuse_prop == Some(prop) { return Some(format!("refused: {id}.{prop} is not allowed")); }
    p.seen.push((id.into(), prop.into(), v.clone()));
    None
}
fn discard(p: &mut Peer, id: &str) { p.discarded.push(id.into()); }

fn batch(wid: &str, w: &[(&str, &str, J)]) -> Event { Event::Op(Op::WrBatch { wid: wid.into(), writes: w.iter().map(|(i, p, v)| (i.to_string(), p.to_string(), v.clone())).collect() }) }
fn one(wid: &str, id: &str, prop: &str, v: J) -> Event { Event::Op(Op::Wr { wid: wid.into(), id: id.into(), prop: prop.into(), value: v }) }

#[test]
fn a_batch_is_applied_in_order_and_answered_once() {
    let e = batch("7", &[("ns::A:x", "a", json!(1)), ("ns::A:x", "b", json!(2)), ("ns::B:y", "c", json!(3))]);
    let w = writes(&e).expect("a write");
    assert_eq!(w.wid(), "7");
    let mut p = Peer::default();
    assert_eq!(w.run(&mut p, made, apply, discard), None);
    assert_eq!(p.seen.iter().map(|(i, k, _)| format!("{i}.{k}")).collect::<Vec<_>>(), ["ns::A:x.a", "ns::A:x.b", "ns::B:y.c"]);
    assert!(p.discarded.is_empty());
}

#[test]
fn a_refused_write_refuses_the_batch_stops_it_and_discards_what_it_started_not_what_was_made() {
    let e = batch("8", &[("ns::A:x", "a", json!(1)), ("ns::B:y", "c", json!(3)), ("ns::A:x", "bad", json!(2)), ("ns::C:z", "d", json!(4))]);
    let mut p = Peer { refuse_prop: Some("bad"), made: vec!["ns::B:y"], ..Default::default() };
    let why = writes(&e).unwrap().run(&mut p, made, apply, discard);
    assert_eq!(why.as_deref(), Some("refused: ns::A:x.bad is not allowed"));
    assert_eq!(p.seen.len(), 2, "the write after the refused one is not applied");
    assert_eq!(p.discarded, ["ns::A:x"], "an entity it started, once; ns::B:y was made before and stays; ns::C:z was not reached");
}

#[test]
fn a_one_write_create_is_a_plain_wr_and_runs_apply_alone() {
    let e = one("9", "ns::A:x", "", json!({"cls": "A", "props": {"a": 1}}));
    assert!(matches!(e, Event::Op(Op::Wr { .. })));
    let w = writes(&e).unwrap();
    assert_eq!(w.len(), 1);
    let mut p = Peer::default();
    assert_eq!(w.run(&mut p, made, apply, discard), None);
    assert_eq!(p.seen.len(), 1);
    let mut p = Peer { refuse_prop: Some(""), ..Default::default() };
    assert!(writes(&e).unwrap().run(&mut p, made, apply, discard).is_some());
    assert!(p.discarded.is_empty(), "a plain write has nothing to take back");
}

#[test]
fn what_is_not_a_write_is_none() {
    assert!(writes(&Event::Op(Op::Bye { why: "x".into() })).is_none());
    assert!(writes(&Event::Duplicate { n: 1 }).is_none());
}

#[test]
fn last_moves_the_picked_writes_to_the_end_keeping_the_order() {
    let e = batch("1", &[("p", "command", json!(["a"])), ("p", "cwd", json!("/tmp")), ("p", "timeout_s", json!(5))]);
    let mut w: Writes = writes(&e).unwrap();
    w.last(|_, prop| prop == "command");
    let mut p = Peer::default();
    w.run(&mut p, made, apply, discard);
    assert_eq!(p.seen.iter().map(|(_, k, _)| k.as_str()).collect::<Vec<_>>(), ["cwd", "timeout_s", "command"]);
}
