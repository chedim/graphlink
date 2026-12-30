//! Glob and Search as entities (docs/fs-search.md): they follow the disk, with no write from the seat after they are made.
mod common;
use common::*;
use graphlink_fs::bridge::Bridge;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("gl-fs-search-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d
}
fn rig(tag: &str, root: &std::path::Path) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, root.to_path_buf());
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b)
}
fn until(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str, want: J) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if seat.cell(eid, prop) == Some(want.clone()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", seat.cell(eid, prop));
        std::thread::sleep(Duration::from_millis(15));
    }
}
fn create(seat: &mut FakeSeat, eid: &str, props: J) { seat.write(&format!("c-{eid}"), eid, "", json!({"props": props})); }
fn f(p: &str) -> J { json!(format!("fs::File:{p}")) }

#[test]
fn a_glob_lists_the_files_and_follows_them_as_they_appear_and_disappear() {
    let root = dir("glob");
    std::fs::create_dir_all(root.join("src/deep")).unwrap();
    std::fs::write(root.join("src/a.rs"), "x").unwrap();
    std::fs::write(root.join("src/deep/b.rs"), "x").unwrap();
    std::fs::write(root.join("c.txt"), "x").unwrap();
    let (mut seat, mut b) = rig("fs-glob", &root);
    create(&mut seat, "fs::Glob:g", json!({"pattern": "**/*.rs"}));
    until(&mut seat, &mut b, "fs::Glob:g", "paths", json!([f("src/a.rs"), f("src/deep/b.rs")]));
    until(&mut seat, &mut b, "fs::Glob:g", "error", json!(""));
    std::fs::write(root.join("new.rs"), "x").unwrap();
    until(&mut seat, &mut b, "fs::Glob:g", "paths", json!([f("new.rs"), f("src/a.rs"), f("src/deep/b.rs")]));
    std::fs::remove_file(root.join("src/a.rs")).unwrap();
    until(&mut seat, &mut b, "fs::Glob:g", "paths", json!([f("new.rs"), f("src/deep/b.rs")]));
    create(&mut seat, "fs::Glob:one", json!({"pattern": "src/*.rs"}));
    until(&mut seat, &mut b, "fs::Glob:one", "paths", json!([]));
    create(&mut seat, "fs::Glob:bad", json!({"pattern": "[a"}));
    let end = Instant::now() + Duration::from_secs(10);
    while !seat.cell("fs::Glob:bad", "error").and_then(|v| v.as_str().map(|s| !s.is_empty())).unwrap_or(false) { b.tick(1.0).unwrap(); seat.pump(); assert!(Instant::now() < end, "a bad pattern says why"); std::thread::sleep(Duration::from_millis(15)); }
}

#[test]
fn a_search_finds_lines_with_context_and_follows_the_files() {
    let root = dir("search");
    std::fs::write(root.join("a.txt"), "one\ntwo needle\nthree\n").unwrap();
    std::fs::write(root.join("b.txt"), "Needle here\n").unwrap();
    let (mut seat, mut b) = rig("fs-search", &root);
    create(&mut seat, "fs::Search:s", json!({"pattern": "needle", "context": 1}));
    until(&mut seat, &mut b, "fs::Search:s", "matches", json!([{"path": "a.txt", "line": 2, "text": "two needle", "before": ["one"], "after": ["three"]}]));
    until(&mut seat, &mut b, "fs::Search:s", "count", json!(1));
    // a file changes on the disk
    std::fs::write(root.join("b.txt"), "x\nneedle again\n").unwrap();
    until(&mut seat, &mut b, "fs::Search:s", "count", json!(2));
    // a write of its own props searches again
    seat.write("w1", "fs::Search:s", "ignore_case", json!(true));
    seat.write("w2", "fs::Search:s", "pattern", json!("NEEDLE"));
    until(&mut seat, &mut b, "fs::Search:s", "count", json!(2));
    std::fs::remove_file(root.join("a.txt")).unwrap();
    until(&mut seat, &mut b, "fs::Search:s", "count", json!(1));
    until(&mut seat, &mut b, "fs::Search:s", "error", json!(""));
}

#[test]
fn a_search_skips_ignored_and_binary_files_and_says_how_many_it_skipped() {
    let root = dir("ignore");
    std::fs::write(root.join(".gitignore"), "skip.txt\n").unwrap();
    std::fs::write(root.join("skip.txt"), "needle\n").unwrap();
    std::fs::write(root.join("keep.txt"), "needle\n").unwrap();
    std::fs::write(root.join("bin.dat"), [b'n', b'e', 0, b'n']).unwrap();
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/in.txt"), "needle\n").unwrap();
    let (mut seat, mut b) = rig("fs-search-ignore", &root);
    create(&mut seat, "fs::Search:s", json!({"pattern": "needle"}));
    until(&mut seat, &mut b, "fs::Search:s", "count", json!(2));
    until(&mut seat, &mut b, "fs::Search:s", "skipped", json!(1));
    create(&mut seat, "fs::Search:all", json!({"pattern": "needle", "ignored": true}));
    until(&mut seat, &mut b, "fs::Search:all", "count", json!(3));
    create(&mut seat, "fs::Search:in", json!({"pattern": "needle", "in": "sub"}));
    until(&mut seat, &mut b, "fs::Search:in", "count", json!(1));
    create(&mut seat, "fs::Search:glob", json!({"pattern": "needle", "in": "*.txt"}));
    until(&mut seat, &mut b, "fs::Search:glob", "count", json!(1));
    create(&mut seat, "fs::Search:bad", json!({"pattern": "("}));
    let end = Instant::now() + Duration::from_secs(10);
    while !seat.cell("fs::Search:bad", "error").and_then(|v| v.as_str().map(|s| !s.is_empty())).unwrap_or(false) { b.tick(1.0).unwrap(); seat.pump(); assert!(Instant::now() < end, "a bad regex says why"); std::thread::sleep(Duration::from_millis(15)); }
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`): a Glob and a Search are the ones a create makes.
#[test]
fn a_glob_and_a_search_made_by_writing_their_props_one_by_one_answer_as_when_created() {
    let root = dir("props");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/a.rs"), "Needle here\nnothing\n").unwrap();
    let (mut seat, mut b) = rig("fs-search-props", &root);
    seat.write("w1", "fs::Glob:g", "pattern", json!("**/*.rs"));
    until(&mut seat, &mut b, "fs::Glob:g", "paths", json!([f("src/a.rs")]));
    seat.write("w2", "fs::Search:s", "pattern", json!("needle"));
    seat.write("w3", "fs::Search:s", "ignore_case", json!(true));
    until(&mut seat, &mut b, "fs::Search:s", "count", json!(1));
}
