//! The Secret entity of the peer (docs/vault.md): a fake seat writes, the peer's bridge answers; the store is Memory, never the machine's.
mod common;
use common::*;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use graphlink_vault::bridge::Bridge;
use graphlink_vault::{Memory, Vault};
use serde_json::json;
use std::sync::Arc;

const VALUE: &str = "s3cr3t-token-value";
const ID: &str = "vault::Secret:work-key";

fn rig_with(tag: &str, vault: Result<Vault, String>) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let mut b = Bridge::new(seat.peer(), NS, vault);
    for _ in 0..30 { b.tick().unwrap(); seat.pump(); }
    (seat, b)
}
fn rig(tag: &str) -> (FakeSeat, Bridge, Arc<Memory>) { let m = Arc::new(Memory::default()); let (s, b) = rig_with(tag, Ok(Vault::new(m.clone()))); (s, b, m) }
fn turns(seat: &mut FakeSeat, b: &mut Bridge, n: usize) { for _ in 0..n { b.tick().unwrap(); seat.pump(); } }
fn refusal(seat: &FakeSeat, w: &str) -> Option<String> { seat.events.iter().find_map(|e| match e { Event::Op(Op::Res { wid, refused: Some(r) }) if wid == w => Some(r.clone()), _ => None }) }
fn nothing_shows(seat: &FakeSeat) { let all = format!("{:?}{:?}", seat.scan(""), seat.events); assert!(!all.contains(VALUE), "the value is on no entity, receipt or event"); }

#[test]
fn a_secret_created_with_its_value_shows_only_that_it_is_set_and_when() {
    let (mut seat, mut b, store) = rig("vt-create");
    seat.write("w1", ID, "", json!({"props": {"value": VALUE}}));
    turns(&mut seat, &mut b, 3);
    assert_eq!(refusal(&seat, "w1"), None);
    assert_eq!(seat.cell(ID, "set"), Some(json!(true)));
    assert!(seat.cell(ID, "set_at").unwrap().as_f64().unwrap() > 1.0e9, "seconds since 1970");
    assert_eq!(store.get_value("work-key").as_deref(), Some(VALUE), "the store holds it");
    assert_eq!(seat.cell(ID, "value"), None);
    nothing_shows(&seat);
}

#[test]
fn a_secret_made_as_the_door_makes_it_is_one_secret_with_its_value() {
    let (mut seat, mut b, store) = rig("vt-door");
    seat.write("w1", ID, "", json!({}));
    turns(&mut seat, &mut b, 3);
    assert_eq!(seat.cell(ID, "set"), Some(json!(false)));
    seat.write("w2", ID, "value", json!(VALUE));
    turns(&mut seat, &mut b, 3);
    assert_eq!((refusal(&seat, "w1"), refusal(&seat, "w2")), (None, None));
    assert_eq!(seat.cell(ID, "set"), Some(json!(true)));
    assert_eq!(store.get_value("work-key").as_deref(), Some(VALUE));
    nothing_shows(&seat);
}

#[test]
fn a_value_written_before_any_create_is_kept_and_the_secret_is_made_after_the_last_write() {
    let (mut seat, mut b, store) = rig("vt-draft");
    seat.write("w1", ID, "value", json!(VALUE));
    turns(&mut seat, &mut b, 4);
    assert_eq!(refusal(&seat, "w1"), None);
    assert_eq!(seat.cell(ID, "set"), Some(json!(true)));
    assert_eq!(store.get_value("work-key").as_deref(), Some(VALUE));
    nothing_shows(&seat);
}

#[test]
fn editing_the_value_replaces_it_and_deleting_the_secret_forgets_it_from_the_store() {
    let (mut seat, mut b, store) = rig("vt-edit");
    seat.write("w1", ID, "", json!({"props": {"value": VALUE}}));
    turns(&mut seat, &mut b, 3);
    seat.write("w2", ID, "value", json!("second-value"));
    turns(&mut seat, &mut b, 3);
    assert_eq!(store.get_value("work-key").as_deref(), Some("second-value"));
    seat.write("w3", ID, "", json!(null));
    turns(&mut seat, &mut b, 3);
    assert_eq!(store.get_value("work-key"), None, "gone from the store");
    assert_eq!(seat.cell(ID, "set"), None, "and the entity is gone");
}

#[test]
fn refusals_say_what_is_wrong_and_never_repeat_the_value() {
    let (mut seat, mut b, store) = rig("vt-refuse");
    seat.write("w1", "vault::Secret:bad name", "value", json!(VALUE));
    seat.write("w2", ID, "", json!({"props": {"value": "two\nlines"}}));
    seat.write("w3", ID, "", json!({"props": {"note": VALUE}}));
    turns(&mut seat, &mut b, 4);
    assert!(refusal(&seat, "w1").unwrap().contains("name"));
    assert!(refusal(&seat, "w2").unwrap().contains("value"));
    assert!(refusal(&seat, "w3").unwrap().contains("value"), "only value is a prop of a Secret");
    seat.write("w4", ID, "", json!({}));
    turns(&mut seat, &mut b, 3);
    seat.write("w5", ID, "set", json!(true));
    seat.write("w6", ID, "value", json!(""));
    turns(&mut seat, &mut b, 3);
    assert!(refusal(&seat, "w5").is_some() && refusal(&seat, "w6").is_some());
    assert_eq!(store.get_value("work-key"), None);
    nothing_shows(&seat);
}

#[test]
fn a_machine_with_no_store_answers_each_secret_with_an_error_in_words() {
    let (mut seat, mut b) = rig_with("vt-nostore", Err("no secret store on this machine: no session".into()));
    seat.write("w1", ID, "", json!({"props": {"value": VALUE}}));
    turns(&mut seat, &mut b, 3);
    assert_eq!(seat.cell(ID, "status"), Some(json!("error")));
    assert!(seat.cell(ID, "error").unwrap().as_str().unwrap().contains("no secret store"));
    nothing_shows(&seat);
}

#[test]
fn the_help_says_how_to_make_a_secret() {
    let (seat, _b, _) = rig("vt-about");
    let t = seat.cell("vault::About:main", "text").unwrap(); let t = t.as_str().unwrap().to_string();
    for want in ["vault::Secret:<name>", "value", "write-only", "set_at"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
}

#[test]
fn secrets_sent_as_one_batch_are_made_with_one_receipt_and_a_refused_batch_makes_none() {
    let (mut seat, mut b, store) = rig("vt-batch");
    seat.write_batch("b1", &[(ID, "value", json!(VALUE)), ("vault::Secret:other", "value", json!("second-value-123"))]);
    turns(&mut seat, &mut b, 4);
    assert_eq!(seat.receipts("b1"), vec![None]);
    assert_eq!(store.get_value("work-key").as_deref(), Some(VALUE));
    assert_eq!(store.get_value("other").as_deref(), Some("second-value-123"));
    nothing_shows(&seat);
    seat.write_batch("b2", &[("vault::Secret:third", "value", json!("third-value-123")), ("vault::Nothing:x", "a", json!(1))]);
    turns(&mut seat, &mut b, 6);
    let r = seat.receipts("b2");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    assert_eq!(store.get_value("third"), None, "the secret the refused batch began is not made");
    assert_eq!(seat.cell("vault::Secret:third", "set"), None);
}
