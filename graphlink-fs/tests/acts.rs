//! The acts `File:<path>:edit:<n>` and `File:<path>:read:<n>` (README.md): created like an append, each says its outcome on itself.
mod common;
use common::*;
use graphlink_fs::bridge::Bridge;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn rig(tag: &str, text: &str) -> (FakeSeat, Bridge, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("gl-fsacts-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("f.txt"), text).unwrap();
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, root.clone());
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    seat.write("a", "fs::File:f.txt", "", json!({"props": {}}));
    for _ in 0..5 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b, root)
}
fn wait(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str, want: J) {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if seat.cell(eid, prop) == Some(want.clone()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", seat.cell(eid, prop));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_edit_replaces_one_match_and_says_how_many() {
    let (mut seat, mut b, root) = rig("edit1", "alpha beta\ngamma\n");
    seat.write("e1", "fs::File:f.txt:edit:1", "", json!({"props": {"old": "beta", "new": "BETA"}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:edit:1", "ok", json!(true));
    assert_eq!(seat.cell("fs::File:f.txt:edit:1", "replacements"), Some(json!(1)));
    assert_eq!(std::fs::read_to_string(root.join("f.txt")).unwrap(), "alpha BETA\ngamma\n");
    wait(&mut seat, &mut b, "fs::File:f.txt", "content", json!("alpha BETA\ngamma\n"));
}

#[test]
fn an_edit_that_matches_more_than_once_needs_all_and_a_refused_edit_writes_nothing() {
    let (mut seat, mut b, root) = rig("edit2", "x x x\n");
    seat.write("e1", "fs::File:f.txt:edit:1", "", json!({"props": {"old": "x", "new": "y"}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:edit:1", "ok", json!(false));
    assert!(seat.cell("fs::File:f.txt:edit:1", "result").and_then(|v| v.as_str().map(|s| s.contains("3"))).unwrap_or(false), "says how many: {:?}", seat.cell("fs::File:f.txt:edit:1", "result"));
    seat.write("e2", "fs::File:f.txt:edit:2", "", json!({"props": {"old": "nope", "new": "y"}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:edit:2", "ok", json!(false));
    seat.write("e3", "fs::File:f.txt:edit:3", "", json!({"props": {"old": "x", "new": "x"}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:edit:3", "ok", json!(false));
    seat.write("e4", "fs::File:f.txt:edit:4", "", json!({"props": {"old": "", "new": "x"}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:edit:4", "ok", json!(false));
    assert_eq!(std::fs::read_to_string(root.join("f.txt")).unwrap(), "x x x\n", "nothing was written");
    seat.write("e5", "fs::File:f.txt:edit:5", "", json!({"props": {"old": "x", "new": "y", "all": true}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:edit:5", "ok", json!(true));
    assert_eq!(seat.cell("fs::File:f.txt:edit:5", "replacements"), Some(json!(3)));
    assert_eq!(std::fs::read_to_string(root.join("f.txt")).unwrap(), "y y y\n");
}

#[test]
fn a_read_publishes_the_window_of_lines_and_the_line_count() {
    let (mut seat, mut b, _root) = rig("read1", "l1\nl2\nl3\nl4\n");
    seat.write("r1", "fs::File:f.txt:read:1", "", json!({"props": {"from": 2, "to": 3}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:read:1", "text", json!("l2\nl3\n"));
    assert_eq!(seat.cell("fs::File:f.txt:read:1", "lines"), Some(json!(4)));
    seat.write("r2", "fs::File:f.txt:read:2", "", json!({"props": {"from": 3}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:read:2", "text", json!("l3\nl4\n"));
    seat.write("r3", "fs::File:f.txt:read:3", "", json!({"props": {"to": 1}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:read:3", "text", json!("l1\n"));
    seat.write("r4", "fs::File:f.txt:read:4", "", json!({"props": {}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:read:4", "text", json!("l1\nl2\nl3\nl4\n"));
    seat.write("r5", "fs::File:f.txt:read:5", "", json!({"props": {"from": 9}}));
    wait(&mut seat, &mut b, "fs::File:f.txt:read:5", "text", json!(""));
}

fn refused_w(seat: &FakeSeat, w: &str) -> bool { seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == w)) }

/// The seat's door makes an entity by writing its props one by one (`entity_create`: one write per prop, no `{props}` create): the act is done once, after the last write.
#[test]
fn an_edit_made_by_writing_its_props_one_by_one_is_done_once_after_the_last_write() {
    let (mut seat, mut b, root) = rig("edit-props", "alpha beta\ngamma\n");
    for (w, p, v) in [("w1", "old", "beta"), ("w2", "new", "BETA")] { seat.write(w, "fs::File:f.txt:edit:1", p, json!(v)); }
    wait(&mut seat, &mut b, "fs::File:f.txt:edit:1", "ok", json!(true));
    assert!(!refused_w(&seat, "w1") && !refused_w(&seat, "w2"));
    assert_eq!(seat.cell("fs::File:f.txt:edit:1", "replacements"), Some(json!(1)));
    assert_eq!(std::fs::read_to_string(root.join("f.txt")).unwrap(), "alpha BETA\ngamma\n");
    seat.write("w3", "fs::File:f.txt:edit:1", "old", json!("x"));   // done: its props are not writable
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(refused_w(&seat, "w3"));
}

#[test]
fn a_read_made_by_writing_its_props_one_by_one_reads_the_window_after_the_last_write() {
    let (mut seat, mut b, _root) = rig("read-props", "one\ntwo\nthree\nfour\n");
    seat.write("w1", "fs::File:f.txt:read:1", "from", json!(2));
    seat.write("w2", "fs::File:f.txt:read:1", "to", json!(3));
    wait(&mut seat, &mut b, "fs::File:f.txt:read:1", "ok", json!(true));
    assert_eq!(seat.cell("fs::File:f.txt:read:1", "text"), Some(json!("two\nthree\n")));
    assert!(!refused_w(&seat, "w1") && !refused_w(&seat, "w2"));
}

/// The seat sends the writes of one setter run as ONE batch (`Op::WrBatch`): the act is made once, with all its props, and the batch has ONE receipt.
#[test]
fn an_edit_sent_as_one_batch_is_done_once_with_one_receipt() {
    let (mut seat, mut b, root) = rig("edit-batch", "alpha beta\ngamma\n");
    seat.write_batch("b1", &[("fs::File:f.txt:edit:1", "old", json!("beta")), ("fs::File:f.txt:edit:1", "new", json!("BETA"))]);
    wait(&mut seat, &mut b, "fs::File:f.txt:edit:1", "ok", json!(true));
    assert_eq!(seat.receipts("b1"), vec![None], "one receipt, accepted");
    assert_eq!(std::fs::read_to_string(root.join("f.txt")).unwrap(), "alpha BETA\ngamma\n");
}

#[test]
fn a_refused_batch_is_one_refusal_and_makes_nothing() {
    let (mut seat, mut b, _root) = rig("ebr", "alpha beta\n");
    seat.write_batch("b1", &[("fs::File:f.txt:edit:2", "old", json!("beta")), ("fs::File:f.txt:edit:2", "new", json!("B")), ("fs::Nothing:x", "a", json!(1))]);
    for _ in 0..12 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let r = seat.receipts("b1");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    assert_eq!(seat.cell("fs::File:f.txt:edit:2", "ok"), None, "the act was not made");
}

#[test]
fn a_create_of_one_write_stays_a_plain_wr_and_is_taken() {
    let (mut seat, mut b, _root) = rig("one-write", "x\n");
    seat.write_batch("b1", &[("fs::File:g.txt", "content", json!("hi"))]);
    wait(&mut seat, &mut b, "fs::File:g.txt", "content", json!("hi"));
    assert_eq!(seat.receipts("b1"), vec![None]);
}
