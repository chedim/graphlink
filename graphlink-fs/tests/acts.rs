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
