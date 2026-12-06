//! The open shell (#1143): ONE long-lived bash the OS peer owns. The seat writes `<ns>::Shell:main.cmd`; the shell keeps its own state between lines; what a line said is published on `.done`
//! (`{id, seq, out, err, rc}`: ONE cell, so a reader never sees one line's output with another's id) and, for a person's eye, on `.out/.err/.rc`; a shell that died is OPENED AGAIN by the next write.
mod common;
use common::*;
use graphlink_os::bridge::Bridge;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

const SHELL: &str = "os::Shell:main";
const CAP: usize = 1500;

fn rig(tag: &str) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut bridge = Bridge::new(peer, NS, Vec::new()).with_shell_cap(CAP);
    for _ in 0..30 { bridge.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, bridge)
}

/// the `done` cell of the line with this id, waiting (bounded) until it shows
fn wait_done(seat: &mut FakeSeat, b: &mut Bridge, id: &str) -> J {
    let end = Instant::now() + Duration::from_secs(8);
    let r = seat.reader();
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if let Some(d) = cell(&r, SHELL, "done") { if d["id"] == json!(id) { return d; } }
        assert!(Instant::now() < end, "the shell never finished {id:?}: done = {:?}", cell(&r, SHELL, "done"));
        std::thread::sleep(Duration::from_millis(10));
    }
}
/// run one line (text, or with an id) and wait for ITS result
fn say(seat: &mut FakeSeat, b: &mut Bridge, wid: &str, id: &str, line: &str) -> J {
    seat.write(wid, SHELL, "cmd", json!({"id": id, "text": line}));
    wait_done(seat, b, id)
}

#[test]
fn the_shell_keeps_its_state_between_lines() {
    let (mut seat, mut b) = rig("sh-state");
    say(&mut seat, &mut b, "w0", "a", "cd /usr && export GL_MARK=kept");
    let d = say(&mut seat, &mut b, "w1", "b", "echo $GL_MARK:$(pwd)");
    assert_eq!(d["out"], json!("kept:/usr"), "the output is the line's own, without the machinery");
    assert_eq!(d["rc"], json!(0));
}

#[test]
fn a_line_without_an_id_gets_one_and_a_text_is_a_line() {
    let (mut seat, mut b) = rig("sh-plain");
    seat.write("w1", SHELL, "cmd", json!("echo plain"));
    let end = Instant::now() + Duration::from_secs(8);
    let r = seat.reader();
    let d = loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if let Some(d) = cell(&r, SHELL, "done") { break d; }
        assert!(Instant::now() < end, "no result");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(d["out"], json!("plain"));
    assert!(d["id"].as_str().map(|s| !s.is_empty()).unwrap_or(false), "an id is made: {d}");
    assert_eq!(cell(&r, SHELL, "out"), Some(json!("plain")), "the last line's output is also on .out");
}

#[test]
fn stderr_exit_code_and_empty_output_are_told_apart() {
    let (mut seat, mut b) = rig("sh-streams");
    let d = say(&mut seat, &mut b, "w1", "e1", "echo to-out; echo to-err >&2; false");
    assert_eq!((d["out"].clone(), d["err"].clone(), d["rc"].clone()), (json!("to-out"), json!("to-err"), json!(1)));
    let d = say(&mut seat, &mut b, "w2", "e2", "true");
    assert_eq!((d["out"].clone(), d["err"].clone(), d["rc"].clone()), (json!(""), json!(""), json!(0)), "a line that says nothing says nothing");
    let d = say(&mut seat, &mut b, "w3", "e3", "(exit 7)");
    assert_eq!(d["rc"], json!(7), "the line's own status, the shell stays");
    let d = say(&mut seat, &mut b, "w4", "e4", "nosuchcommand_xyz");
    assert_eq!(d["rc"], json!(127));
    assert!(d["err"].as_str().unwrap().contains("nosuchcommand_xyz"), "{d}");
}

#[test]
fn output_that_comes_slowly_is_one_result_when_the_line_ends() {
    let (mut seat, mut b) = rig("sh-slow");
    let d = say(&mut seat, &mut b, "w1", "s1", "echo first; sleep 0.4; echo second; sleep 0.4; printf third");
    assert_eq!(d["out"], json!("first\nsecond\nthird"), "no output without a final newline is lost, none is cut early");
}

#[test]
fn two_lines_in_a_row_each_get_their_own_output() {
    let (mut seat, mut b) = rig("sh-two");
    seat.write("w1", SHELL, "cmd", json!({"id": "A", "text": "sleep 0.3; echo from-A"}));
    seat.write("w2", SHELL, "cmd", json!({"id": "B", "text": "echo from-B"}));
    let end = Instant::now() + Duration::from_secs(8);
    let r = seat.reader();
    let mut seen: Vec<J> = Vec::new();
    while !seen.iter().any(|d| d["id"] == json!("B")) {
        b.tick(1_000.0).unwrap(); seat.pump();
        if let Some(d) = cell(&r, SHELL, "done") { if seen.last() != Some(&d) { seen.push(d); } }
        assert!(Instant::now() < end, "never finished: {seen:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    for d in &seen {
        match d["id"].as_str().unwrap() { "A" => assert_eq!(d["out"], json!("from-A")), "B" => assert_eq!(d["out"], json!("from-B")), x => panic!("{x}") }
    }
    let seqs: Vec<i64> = seen.iter().map(|d| d["seq"].as_i64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "the sequence only grows: {seqs:?}");
}

#[test]
fn a_command_that_reads_its_input_does_not_eat_the_next_line() {
    let (mut seat, mut b) = rig("sh-stdin");
    let d = say(&mut seat, &mut b, "w1", "c1", "cat");
    assert_eq!(d["out"], json!(""), "cat sees an empty input, not the shell's pipe");
    let d = say(&mut seat, &mut b, "w2", "c2", "echo still-here");
    assert_eq!(d["out"], json!("still-here"));
}

#[test]
fn a_line_that_does_not_parse_is_answered_not_swallowed() {
    let (mut seat, mut b) = rig("sh-syntax");
    let d = say(&mut seat, &mut b, "w1", "p1", "echo 'never closed");
    assert_eq!(d["rc"], json!(2));
    assert!(!d["err"].as_str().unwrap().is_empty(), "the parse error is told: {d}");
    let d = say(&mut seat, &mut b, "w2", "p2", "echo next");
    assert_eq!(d["out"], json!("next"), "the shell was not left waiting for the quote");
}

#[test]
fn a_long_output_is_cut_in_the_middle_and_says_so() {
    let (mut seat, mut b) = rig("sh-long");
    let d = say(&mut seat, &mut b, "w1", "l1", "seq 1 5000");
    let out = d["out"].as_str().unwrap();
    assert!(out.len() <= CAP, "the output fits the owner's cap: {} bytes", out.len());
    assert!(out.starts_with("1\n2\n") && out.trim_end().ends_with("5000"), "head and tail are kept: {:?}…{:?}", &out[..12], &out[out.len() - 12..]);
    assert!(out.contains("cut"), "the cut is told");
    let d = say(&mut seat, &mut b, "w2", "l2", "echo ok");
    assert_eq!(d["out"], json!("ok"), "and the next line is clean");
}

#[test]
fn a_shell_that_died_answers_its_line_and_is_opened_again_by_the_next_write() {
    let (mut seat, mut b) = rig("sh-reopen");
    say(&mut seat, &mut b, "w1", "r1", "echo first");
    let d = say(&mut seat, &mut b, "w2", "r2", "echo bye; exit 3");
    assert_eq!(d["rc"], json!(3), "the death is the line's answer: {d}");
    assert!(d["out"].as_str().unwrap().contains("bye"), "{d}");
    let r = seat.reader();
    assert_eq!(cell(&r, SHELL, "alive"), Some(json!(false)));
    let d = say(&mut seat, &mut b, "w3", "r3", "echo back again");
    assert_eq!(d["out"], json!("back again"));
    assert_eq!(d["rc"], json!(0), "a fresh shell does not carry the dead one's code");
    assert_eq!(cell(&r, SHELL, "alive"), Some(json!(true)));
}

#[test]
fn the_sequence_does_not_restart_with_the_peer() {
    let (mut seat1, mut b1) = rig("sh-seq1");
    let s1 = say(&mut seat1, &mut b1, "w1", "q1", "true")["seq"].as_i64().unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let (mut seat2, mut b2) = rig("sh-seq2");
    let s2 = say(&mut seat2, &mut b2, "w1", "q2", "true")["seq"].as_i64().unwrap();
    assert!(s2 > s1, "a peer that started later numbers later ({s1} then {s2})");
}

#[test]
fn a_line_that_runs_too_long_is_signalled_and_answered_instead_of_being_waited_for() {
    // the seat waits for a line's answer for ever otherwise: a line that runs past the owner's timeout has its processes signalled (the shell itself is not touched), so the line ends and is answered
    let mut seat = FakeSeat::start("sh-timeout");
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, Vec::new()).with_shell_cap(CAP).with_line_timeout(Duration::from_millis(300));
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    seat.write("w1", SHELL, "cmd", json!({"id": "slow", "text": "sleep 30"}));
    let d = wait_done(&mut seat, &mut b, "slow");
    assert!(d["rc"].as_i64().unwrap() != 0, "the interrupted line is answered with a non-zero code, not left running: {d}");
    // the shell survives the signal: the next line runs on the SAME shell (its state is kept)
    let d = say(&mut seat, &mut b, "w2", "after", "echo alive");
    assert_eq!(d["out"], json!("alive"), "the shell was not killed by the timeout: {d}");
}

#[test]
fn a_line_waits_for_what_it_backgrounds_so_nothing_is_orphaned() {
    // without this a line `cmd &` ended at once and left the command running for ever, untracked (so the line timeout could not see it)
    let (mut seat, mut b) = rig("sh-bg");
    let d = say(&mut seat, &mut b, "w1", "bg", "(sleep 1; echo done) & echo now");
    assert!(d["out"].as_str().unwrap().contains("now"), "{d}");
    assert!(d["out"].as_str().unwrap().contains("done"), "the backgrounded job was waited for before the line ended: {d}");
}
