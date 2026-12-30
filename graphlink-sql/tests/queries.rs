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
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if seat.cell(eid, prop) == Some(want.clone()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", seat.cell(eid, prop));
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
    for p in ["started", "finished", "ms"] { assert!(seat.cell(e, p).is_some(), "{p} is shown"); }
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
    assert!(seat.cell("sql::Query:bad", "error").and_then(|v| v.as_str().map(String::from)).unwrap().contains("nope"));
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
    while seat.cell("sql::Query:d", "status").is_some() { b.tick(1_000.0).unwrap(); seat.pump(); assert!(Instant::now() < end, "never retired"); std::thread::sleep(Duration::from_millis(20)); }
    let n: i64 = rusqlite::Connection::open(&f).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2, "the rows stay deleted: removing the entity undoes nothing");
}

#[test]
fn the_statement_cache_parses_a_text_once_and_says_how_many_times_it_was_reused() {
    let f = db("cache");
    let (mut seat, mut b) = rig("sql-cache", &f, "ro");
    make(&mut seat, "w1", "a", json!({"sql": "SELECT count(*) AS n FROM t"}));
    wait(&mut seat, &mut b, "sql::Query:a", "status", json!("ok"));
    assert_eq!((seat.cell("sql::Query:a", "prepared"), seat.cell("sql::Query:a", "reused")), (Some(json!(1)), Some(json!(0))));
    make(&mut seat, "w2", "b", json!({"sql": "SELECT count(*) AS n FROM t"}));
    wait(&mut seat, &mut b, "sql::Query:b", "status", json!("ok"));
    assert_eq!((seat.cell("sql::Query:b", "prepared"), seat.cell("sql::Query:b", "reused")), (Some(json!(1)), Some(json!(1))), "the same text was run from the cache");
    make(&mut seat, "w3", "c", json!({"sql": "SELECT a FROM t"}));
    wait(&mut seat, &mut b, "sql::Query:c", "status", json!("ok"));
    assert_eq!((seat.cell("sql::Query:c", "prepared"), seat.cell("sql::Query:c", "reused")), (Some(json!(2)), Some(json!(1))));
}

#[test]
fn a_long_query_does_not_hold_the_turn_and_the_next_one_waits_its_turn_on_the_connection() {
    let f = db("slow");
    let (mut seat, mut b) = rig("sql-slow", &f, "ro");
    make(&mut seat, "w1", "slow", json!({"sql": "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x < 30000000) SELECT count(*) AS n FROM c"}));
    make(&mut seat, "w2", "fast", json!({"sql": "SELECT 1 AS one"}));
    let mut worst = Duration::ZERO;
    let end = Instant::now() + Duration::from_secs(120);
    let mut fast_before_slow = false;
    while seat.cell("sql::Query:slow", "status") != Some(json!("ok")) {
        let t = Instant::now();
        b.tick(1_000.0).unwrap(); seat.pump();
        worst = worst.max(t.elapsed());
        if seat.cell("sql::Query:fast", "status").is_some() && seat.cell("sql::Query:slow", "status").is_none() { fast_before_slow = true; }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(worst < Duration::from_millis(250), "a turn took {worst:?} while a query ran");
    assert!(!fast_before_slow, "queries run in the order they were created");
    wait(&mut seat, &mut b, "sql::Query:fast", "rows", json!([{"one": 1}]));
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`: one write per prop, no `{props}` create): the statement runs once, after the last write.
#[test]
fn a_query_made_by_writing_its_props_one_by_one_runs_once_after_the_last_write() {
    let f = db("props");
    let (mut seat, mut b) = rig("sql-props", &f, "ro");
    seat.write("w1", "sql::Query:pp", "sql", json!("SELECT a FROM t WHERE a > ? ORDER BY a"));
    seat.write("w2", "sql::Query:pp", "params", json!([1]));
    seat.write("w3", "sql::Query:pp", "max_rows", json!(1));
    wait(&mut seat, &mut b, "sql::Query:pp", "status", json!("ok"));
    wait(&mut seat, &mut b, "sql::Query:pp", "rows", json!([{"a": 2}]));
    let refused = |w: &str| seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == w));
    assert!(!refused("w1") && !refused("w2") && !refused("w3"));
}

#[test]
fn a_query_written_without_sql_is_made_as_an_error_not_silence() {
    let f = db("nosql");
    let (mut seat, mut b) = rig("sql-nosql", &f, "ro");
    seat.write("w1", "sql::Query:ns", "params", json!([1]));
    wait(&mut seat, &mut b, "sql::Query:ns", "status", json!("error"));
}

/// The seat sends the writes of one setter run as ONE batch: the statement runs once, one receipt.
#[test]
fn a_query_sent_as_one_batch_runs_once_with_one_receipt() {
    let f = db("batch");
    let (mut seat, mut b) = rig("sql-batch", &f, "ro");
    seat.write_batch("b1", &[("sql::Query:bb", "sql", json!("SELECT a FROM t WHERE a > ? ORDER BY a")), ("sql::Query:bb", "params", json!([1])), ("sql::Query:bb", "max_rows", json!(1))]);
    wait(&mut seat, &mut b, "sql::Query:bb", "rows", json!([{"a": 2}]));
    assert_eq!(seat.receipts("b1"), vec![None]);
}

#[test]
fn a_refused_batch_runs_no_statement() {
    let f = db("batch-refused");
    let (mut seat, mut b) = rig("sql-bref", &f, "ro");
    seat.write_batch("b1", &[("sql::Query:rr", "sql", json!("SELECT 1")), ("sql::Query:rr", "nope", json!(1))]);
    for _ in 0..15 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let r = seat.receipts("b1");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    assert_eq!(seat.cell("sql::Query:rr", "status"), None, "the statement did not run");
}
