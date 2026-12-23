//! The queries of a SQLite file as a graph (README.md): creating a query entity runs it, and its result is read back as props of the same entity.
mod common;
use common::*;
use graphlink_sql::bridge::Bridge;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn db(tag: &str) -> std::path::PathBuf {
    let f = std::env::temp_dir().join(format!("gl-sql-{}-{tag}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&f);
    let cx = rusqlite::Connection::open(&f).unwrap();
    cx.execute_batch("CREATE TABLE t(a INTEGER, b TEXT); INSERT INTO t VALUES (1,'x'),(2,'y'),(3,'z');").unwrap();
    f
}
fn rig(tag: &str, file: &std::path::Path, mode: &str) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, file.to_path_buf(), mode);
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
fn make(seat: &mut FakeSeat, wid: &str, name: &str, props: J) { seat.write(wid, &format!("sql::Query:{name}"), "", json!({"cls": "Query", "props": props})); }

#[test]
fn creating_a_query_runs_it_and_the_result_reads_back_on_the_entity() {
    let f = db("rows");
    let (mut seat, mut b) = rig("sql-rows", &f, "ro");
    make(&mut seat, "w1", "all", json!({"sql": "SELECT a, b FROM t WHERE a > ? ORDER BY a", "params": [1]}));
    let e = "sql::Query:all";
    wait(&mut seat, &mut b, e, "status", json!("ok"));
    wait(&mut seat, &mut b, e, "rows", json!([{"a": 2, "b": "y"}, {"a": 3, "b": "z"}]));
    wait(&mut seat, &mut b, e, "columns", json!(["a", "b"]));
    wait(&mut seat, &mut b, e, "rows_affected", json!(0));
    let r = seat.reader();
    for p in ["started", "finished", "ms"] { assert!(cell(&r, e, p).is_some(), "{p} is shown"); }
}

#[test]
fn max_rows_cuts_the_rows_and_says_so() {
    let f = db("max");
    let (mut seat, mut b) = rig("sql-max", &f, "ro");
    make(&mut seat, "w1", "m", json!({"sql": "SELECT a FROM t ORDER BY a", "params": [], "max_rows": 2}));
    wait(&mut seat, &mut b, "sql::Query:m", "rows", json!([{"a": 1}, {"a": 2}]));
    wait(&mut seat, &mut b, "sql::Query:m", "truncated", json!(true));
}

#[test]
fn a_failing_statement_shows_the_error_on_the_entity() {
    let f = db("err");
    let (mut seat, mut b) = rig("sql-err", &f, "ro");
    make(&mut seat, "w1", "bad", json!({"sql": "SELECT nope FROM t", "params": []}));
    wait(&mut seat, &mut b, "sql::Query:bad", "status", json!("error"));
    let r = seat.reader();
    assert!(cell(&r, "sql::Query:bad", "error").and_then(|v| v.as_str().map(String::from)).unwrap().contains("nope"));
}

#[test]
fn a_read_only_file_refuses_a_write_and_a_read_write_file_makes_it() {
    let f = db("modes");
    let (mut seat, mut b) = rig("sql-ro", &f, "ro");
    make(&mut seat, "w1", "ins", json!({"sql": "INSERT INTO t VALUES (9,'q')", "params": []}));
    wait(&mut seat, &mut b, "sql::Query:ins", "status", json!("error"));
    drop((seat, b));
    let (mut seat, mut b) = rig("sql-rw", &f, "rw");
    make(&mut seat, "w2", "ins", json!({"sql": "INSERT INTO t VALUES (?, ?)", "params": [9, "q"]}));
    wait(&mut seat, &mut b, "sql::Query:ins", "rows_affected", json!(1));
    let n: i64 = rusqlite::Connection::open(&f).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 4, "the file matches the graph");
}

#[test]
fn deleting_the_entity_removes_it_from_the_graph_and_leaves_the_database() {
    let f = db("del");
    let (mut seat, mut b) = rig("sql-del", &f, "rw");
    make(&mut seat, "w1", "d", json!({"sql": "DELETE FROM t WHERE a = 1", "params": []}));
    wait(&mut seat, &mut b, "sql::Query:d", "rows_affected", json!(1));
    seat.write("w2", "sql::Query:d", "", J::Null);
    let end = Instant::now() + Duration::from_secs(8);
    let r = seat.reader();
    while cell(&r, "sql::Query:d", "status").is_some() { b.tick(1_000.0).unwrap(); seat.pump(); assert!(Instant::now() < end, "never retired"); std::thread::sleep(Duration::from_millis(20)); }
    let n: i64 = rusqlite::Connection::open(&f).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2, "the rows stay deleted: removing the entity undoes nothing");
}
