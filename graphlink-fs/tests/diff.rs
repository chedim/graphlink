//! `fs::Diff:<key>` (README.md): the seat writes `left` and `right`, the peer publishes `diff` and `error`.
mod common;
use common::*;
use graphlink_fs::bridge::Bridge;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("gl-fsdiff-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d
}
fn rig(tag: &str, root: &std::path::Path) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, root.to_path_buf());
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b)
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
fn pair(seat: &mut FakeSeat, key: &str) {
    seat.write("d1", &format!("fs::Diff:{key}"), "left", json!("fs::File:a.txt"));
    seat.write("d2", &format!("fs::Diff:{key}"), "right", json!("fs::File:b.txt"));
}

#[test]
fn two_files_give_hunks_with_lines_removed_and_added() {
    let root = dir("hunks");
    std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(root.join("b.txt"), "one\n2\nthree\nfour\n").unwrap();
    let (mut seat, mut b) = rig("diff-hunks", &root);
    pair(&mut seat, "k");
    wait(&mut seat, &mut b, "fs::Diff:k", "diff", json!([
        {"left_line": 2, "right_line": 2, "removed": ["two"], "added": ["2"]},
        {"left_line": 4, "right_line": 4, "removed": [], "added": ["four"]}]));
    assert_eq!(seat.cell("fs::Diff:k", "error"), Some(json!("")));
}

#[test]
fn the_same_files_give_an_empty_list() {
    let root = dir("same");
    std::fs::write(root.join("a.txt"), "x\n").unwrap();
    std::fs::write(root.join("b.txt"), "x\n").unwrap();
    let (mut seat, mut b) = rig("diff-same", &root);
    pair(&mut seat, "k");
    wait(&mut seat, &mut b, "fs::Diff:k", "diff", json!([]));
}

#[test]
fn the_diff_is_made_again_when_a_file_changes() {
    let root = dir("again");
    std::fs::write(root.join("a.txt"), "x\n").unwrap();
    std::fs::write(root.join("b.txt"), "x\n").unwrap();
    let (mut seat, mut b) = rig("diff-again", &root);
    pair(&mut seat, "k");
    wait(&mut seat, &mut b, "fs::Diff:k", "diff", json!([]));
    seat.write("w", "fs::File:b.txt", "content", json!("y\n"));
    wait(&mut seat, &mut b, "fs::Diff:k", "diff", json!([{"left_line": 1, "right_line": 1, "removed": ["x"], "added": ["y"]}]));
}

#[test]
fn a_file_that_is_absent_or_not_text_is_an_error_and_not_a_diff() {
    let root = dir("err");
    std::fs::write(root.join("a.txt"), "x\n").unwrap();
    let (mut seat, mut b) = rig("diff-err", &root);
    pair(&mut seat, "k");
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let e = seat.cell("fs::Diff:k", "error").and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    assert!(e.contains("b.txt"), "the error names the absent file: {e}");
    assert_eq!(seat.cell("fs::Diff:k", "diff"), Some(J::Null));
    std::fs::write(root.join("b.txt"), [0xffu8, 0xfe, 0x00]).unwrap();
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        let e = seat.cell("fs::Diff:k", "error").and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        if e.contains("not text") { break; }
        assert!(Instant::now() < end, "never said not text: {e}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn deleting_the_diff_leaves_the_files_alone() {
    let root = dir("del");
    std::fs::write(root.join("a.txt"), "x\n").unwrap();
    std::fs::write(root.join("b.txt"), "y\n").unwrap();
    let (mut seat, mut b) = rig("diff-del", &root);
    pair(&mut seat, "k");
    wait(&mut seat, &mut b, "fs::Diff:k", "error", json!(""));
    seat.write("w", "fs::Diff:k", "", J::Null);
    for _ in 0..40 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(root.join("a.txt").exists() && root.join("b.txt").exists());
}

#[test]
fn the_about_text_names_diff() {
    let d = dir("about");
    let (seat, _b) = rig("diff-about", &d);
    let t = seat.cell("fs::About:main", "text").unwrap();
    for want in ["fs::Diff:<key>", "left", "right", "diff", "error", "removed", "added"] { assert!(t.as_str().unwrap().contains(want), "{want}"); }
}
