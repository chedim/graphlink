//! Timers as a graph (README.md): creating an entity arms it, a turn at or after `at` fires it, and the entity shows the receipt; writing `at` re-arms or (null) disarms; deleting disarms.
mod common;
use common::*;
use graphlink_cron::bridge::Bridge;
use serde_json::{json, Value as J};

fn rig(tag: &str) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS);
    for _ in 0..30 { b.tick(100.0).unwrap(); seat.pump(); }
    (seat, b)
}
/// turns at the clock `now` until the seat has taken what the peer published
fn turns(seat: &mut FakeSeat, b: &mut Bridge, now: f64) { for _ in 0..30 { b.tick(now).unwrap(); seat.pump(); } }

#[test]
fn creating_a_cron_arms_it_and_it_fires_once_at_its_time() {
    let (mut seat, mut b) = rig("cron-fire");
    seat.write("w1", "cron::Cron:t", "", json!({"cls": "Cron", "props": {"at": 150.0}}));
    turns(&mut seat, &mut b, 120.0);
    assert_eq!(seat.cell("cron::Cron:t", "armed"), Some(json!(true)));
    assert_eq!(seat.cell("cron::Cron:t", "at"), Some(json!(150.0)));
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(J::Null), "not yet");
    turns(&mut seat, &mut b, 151.5);
    assert_eq!(seat.cell("cron::Cron:t", "armed"), Some(json!(false)));
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(json!(151.5)), "the turn that fired it");
    assert_eq!(seat.cell("cron::Cron:t", "status"), Some(json!("ok")));
    assert_eq!(seat.cell("cron::Cron:t", "rc"), Some(json!(0)));
    turns(&mut seat, &mut b, 400.0);
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(json!(151.5)), "once: a later turn does not fire it again");
}

#[test]
fn writing_at_re_arms_and_clears_the_last_firing() {
    let (mut seat, mut b) = rig("cron-rearm");
    seat.write("w1", "cron::Cron:t", "", json!({"cls": "Cron", "props": {"at": 110.0}}));
    turns(&mut seat, &mut b, 111.0);
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(json!(111.0)));
    seat.write("w2", "cron::Cron:t", "at", json!(200.0));
    turns(&mut seat, &mut b, 150.0);
    assert_eq!(seat.cell("cron::Cron:t", "armed"), Some(json!(true)));
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(J::Null), "a new schedule clears the last receipt");
    turns(&mut seat, &mut b, 200.0);
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(json!(200.0)));
}

#[test]
fn a_null_at_disarms_and_the_time_passes_without_a_firing() {
    let (mut seat, mut b) = rig("cron-null");
    seat.write("w1", "cron::Cron:t", "", json!({"cls": "Cron", "props": {"at": 150.0}}));
    turns(&mut seat, &mut b, 120.0);
    seat.write("w2", "cron::Cron:t", "at", J::Null);
    turns(&mut seat, &mut b, 500.0);
    assert_eq!(seat.cell("cron::Cron:t", "armed"), Some(json!(false)));
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(J::Null));
}

#[test]
fn deleting_the_entity_disarms_it_and_it_leaves_the_graph() {
    let (mut seat, mut b) = rig("cron-delete");
    seat.write("w1", "cron::Cron:t", "", json!({"cls": "Cron", "props": {"at": 150.0}}));
    turns(&mut seat, &mut b, 120.0);
    seat.write("w2", "cron::Cron:t", "", J::Null);
    turns(&mut seat, &mut b, 500.0);
    assert_eq!(seat.cell("cron::Cron:t", "fired"), None, "a removed timer never fires");
    assert_eq!(seat.cell("cron::Cron:t", "armed"), None, "and is out of the graph");
}

#[test]
fn an_entity_without_at_is_only_a_description_and_other_props_are_refused() {
    let (mut seat, mut b) = rig("cron-bare");
    seat.write("w1", "cron::Cron:t", "", json!({"cls": "Cron", "props": {}}));
    turns(&mut seat, &mut b, 500.0);
    assert_eq!(seat.cell("cron::Cron:t", "armed"), Some(json!(false)), "creating an entity creates an entity");
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(J::Null));
    seat.write("w2", "cron::Cron:t", "at", json!("soon"));
    seat.write("w3", "cron::Cron:t", "fired", json!(1.0));
    turns(&mut seat, &mut b, 600.0);
    assert_eq!(seat.cell("cron::Cron:t", "armed"), Some(json!(false)), "a text is no epoch second; the receipt is not writable");
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(J::Null));
}

#[test]
fn an_at_in_the_past_fires_at_the_next_turn() {
    let (mut seat, mut b) = rig("cron-past");
    seat.write("w1", "cron::Cron:t", "", json!({"cls": "Cron", "props": {"at": 50.0}}));
    turns(&mut seat, &mut b, 300.0);
    assert_eq!(seat.cell("cron::Cron:t", "fired"), Some(json!(300.0)));
}

/// The peer says what it is (#1143): `<ns>::About:main` has a one-line `doc` and a help `text` that names how a timer is armed, re-armed and disarmed, and what is read on it.
#[test]
fn the_peer_writes_its_own_doc_and_help_on_its_about_entity() {
    let (seat, _b) = rig("cron-about");
    let doc = seat.cell("cron::About:main", "doc").expect("the peer publishes its doc");
    let text = seat.cell("cron::About:main", "text").expect("and its help text");
    assert!(doc.as_str().map_or(false, |x| !x.is_empty() && x.len() < 200), "one short line: {doc}");
    let t = text.as_str().unwrap_or("");
    for want in ["cron::Cron:<name>", "at", "armed", "status", "rc", "fired", "disarm"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`): `at` written alone makes the timer and arms it.
#[test]
fn a_cron_made_by_writing_its_at_arms_it_as_a_create_with_at_does() {
    let (mut seat, mut b) = rig("cron-props");
    seat.write("w1", "cron::Cron:t", "at", json!(150.0));
    turns(&mut seat, &mut b, 120.0);
    assert_eq!(seat.cell("cron::Cron:t", "armed"), Some(json!(true)));
    turns(&mut seat, &mut b, 151.0);
    assert_eq!(seat.cell("cron::Cron:t", "status"), Some(json!("ok")));
}

/// The seat sends the writes of one setter run as ONE batch: one receipt, the timer is armed.
#[test]
fn a_cron_sent_as_one_batch_is_armed_with_one_receipt() {
    let (mut seat, mut b) = rig("cron-batch");
    seat.write_batch("b1", &[("cron::Cron:t", "", json!({"cls": "Cron", "props": {}})), ("cron::Cron:t", "at", json!(150.0))]);
    turns(&mut seat, &mut b, 120.0);
    assert_eq!(seat.receipts("b1"), vec![None]);
    assert_eq!(seat.cell("cron::Cron:t", "armed"), Some(json!(true)));
    turns(&mut seat, &mut b, 151.0);
    assert_eq!(seat.cell("cron::Cron:t", "status"), Some(json!("ok")));
}

#[test]
fn a_refused_batch_arms_nothing_it_made_here() {
    let (mut seat, mut b) = rig("cron-bref");
    seat.write_batch("b1", &[("cron::Cron:r", "at", json!(150.0)), ("cron::Nothing:x", "a", json!(1))]);
    turns(&mut seat, &mut b, 120.0);
    let r = seat.receipts("b1");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    turns(&mut seat, &mut b, 151.0);
    assert_eq!(seat.cell("cron::Cron:r", "status"), None, "the timer it armed is taken back");
}
