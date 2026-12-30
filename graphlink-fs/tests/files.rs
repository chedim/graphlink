//! The files of a directory as a graph (README.md): attaching, changing and removing an entity change the disk, and the disk changes the entity.
mod common;
use common::*;
use graphlink_fs::bridge::Bridge;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("gl-fs-{}-{tag}", std::process::id()));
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

#[test]
fn creating_a_file_entity_with_content_writes_the_file_and_it_reads_back() {
    let root = dir("create");
    let (mut seat, mut b) = rig("fs-create", &root);
    seat.write("w1", "fs::File:a/b.txt", "", json!({"cls": "File", "props": {"content": "hi"}}));
    wait(&mut seat, &mut b, "fs::File:a/b.txt", "content", json!("hi"));
    assert_eq!(std::fs::read_to_string(root.join("a/b.txt")).unwrap(), "hi", "the disk matches the graph");
}

#[test]
fn writing_content_changes_the_disk_and_a_change_on_the_disk_changes_the_graph() {
    let root = dir("change");
    std::fs::write(root.join("n.txt"), "one").unwrap();
    let (mut seat, mut b) = rig("fs-change", &root);
    seat.write("w1", "fs::File:n.txt", "", json!({"cls": "File", "props": {}}));
    wait(&mut seat, &mut b, "fs::File:n.txt", "content", json!("one"));
    seat.write("w2", "fs::File:n.txt", "content", json!("two"));
    wait(&mut seat, &mut b, "fs::File:n.txt", "content", json!("two"));
    assert_eq!(std::fs::read_to_string(root.join("n.txt")).unwrap(), "two");
    std::fs::write(root.join("n.txt"), "three").unwrap();
    wait(&mut seat, &mut b, "fs::File:n.txt", "content", json!("three"));
}

#[test]
fn deleting_the_entity_deletes_the_file() {
    let root = dir("delete");
    std::fs::write(root.join("d.txt"), "x").unwrap();
    let (mut seat, mut b) = rig("fs-delete", &root);
    seat.write("w1", "fs::File:d.txt", "", json!({"cls": "File", "props": {}}));
    wait(&mut seat, &mut b, "fs::File:d.txt", "exists", json!(true));
    seat.write("w2", "fs::File:d.txt", "", J::Null);
    for _ in 0..40 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(!root.join("d.txt").exists(), "the file is gone with its entity");
}

#[test]
fn a_path_outside_the_root_is_refused_and_nothing_is_written() {
    let root = dir("out");
    let (mut seat, mut b) = rig("fs-out", &root);
    seat.write("w1", "fs::File:../escape.txt", "", json!({"cls": "File", "props": {"content": "no"}}));
    for _ in 0..40 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(!root.parent().unwrap().join("escape.txt").exists());
}

#[test]
fn an_append_act_adds_text_to_the_end_of_the_file_and_records_its_delivery() {
    let root = dir("append");
    std::fs::write(root.join("log.txt"), "a\n").unwrap();
    let (mut seat, mut b) = rig("fs-append", &root);
    seat.write("w1", "fs::File:log.txt", "", json!({"cls": "File", "props": {}}));
    seat.write("w2", "fs::File:log.txt:append:1", "", json!({"cls": "Append", "props": {"text": "b\n"}}));
    seat.write("w3", "fs::File:log.txt:append:2", "", json!({"cls": "Append", "props": {"text": "c\n"}}));
    wait(&mut seat, &mut b, "fs::File:log.txt:append:2", "delivered", json!(true));
    assert_eq!(std::fs::read_to_string(root.join("log.txt")).unwrap(), "a\nb\nc\n");
    wait(&mut seat, &mut b, "fs::File:log.txt", "content", json!("a\nb\nc\n"));
    seat.write("w4", "fs::File:log.txt:append:2", "", json!({"cls": "Append", "props": {"text": "c\n"}}));
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert_eq!(std::fs::read_to_string(root.join("log.txt")).unwrap(), "a\nb\nc\n", "a repeated act does nothing");
}

#[test]
fn a_move_is_a_create_at_the_new_path_with_the_content_and_a_delete_of_the_old() {
    let root = dir("move");
    std::fs::write(root.join("old.txt"), "body").unwrap();
    let (mut seat, mut b) = rig("fs-move", &root);
    seat.write("w1", "fs::File:old.txt", "", json!({"cls": "File", "props": {}}));
    wait(&mut seat, &mut b, "fs::File:old.txt", "content", json!("body"));
    seat.write("w2", "fs::File:sub/new.txt", "", json!({"cls": "File", "props": {"content": "body"}}));
    seat.write("w3", "fs::File:old.txt", "", J::Null);
    wait(&mut seat, &mut b, "fs::File:sub/new.txt", "content", json!("body"));
    for _ in 0..20 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(!root.join("old.txt").exists(), "the old path is gone");
    assert_eq!(std::fs::read_to_string(root.join("sub/new.txt")).unwrap(), "body");
}

#[test]
fn writing_the_text_of_an_append_act_makes_it() {
    let root = dir("append-text");
    let (mut seat, mut b) = rig("fs-append-text", &root);
    seat.write("w1", "fs::File:l.txt:append:1", "text", json!("x\n"));
    wait(&mut seat, &mut b, "fs::File:l.txt:append:1", "delivered", json!(true));
    assert_eq!(std::fs::read_to_string(root.join("l.txt")).unwrap(), "x\n");
}

/// The peer says what it is (#1143): `<ns>::About:main` has a one-line `doc` and a help `text` that names how a file is made, changed, removed and appended, and what is read on it.
#[test]
fn the_peer_writes_its_own_doc_and_help_on_its_about_entity() {
    let d = dir("about");
    let (seat, _b) = rig("fs-about", &d);
    let doc = seat.cell("fs::About:main", "doc").expect("the peer publishes its doc");
    let text = seat.cell("fs::About:main", "text").expect("and its help text");
    assert!(doc.as_str().map_or(false, |x| !x.is_empty() && x.len() < 200), "one short line: {doc}");
    let t = text.as_str().unwrap_or("");
    for want in ["fs::File:<path>", "relative to the root", "content", "exists", "size", "mtime", "not text", "fs::File:<path>:append:<n>", "delivered", "result"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
}

#[test]
fn a_file_made_by_writing_its_content_is_the_one_a_create_with_content_makes() {
    let root = dir("create-prop");
    let (mut seat, mut b) = rig("fs-create-prop", &root);
    seat.write("w1", "fs::File:a/c.txt", "content", json!("hi"));
    wait(&mut seat, &mut b, "fs::File:a/c.txt", "content", json!("hi"));
    assert_eq!(std::fs::read_to_string(root.join("a/c.txt")).unwrap(), "hi");
}
