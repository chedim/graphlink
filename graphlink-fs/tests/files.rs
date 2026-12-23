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
    let r = seat.reader();
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if cell(&r, eid, prop) == Some(want.clone()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", cell(&r, eid, prop));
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
