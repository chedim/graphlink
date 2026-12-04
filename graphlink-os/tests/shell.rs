//! The open shell (#1143): ONE long-lived bash the OS peer owns. The seat writes `<ns>::Shell:main.cmd`; the shell keeps its own state between lines; what it says is published on
//! `.out`; a shell that died is OPENED AGAIN by the next write (the pipe is always there).
mod common;
use common::*;
use graphlink_os::bridge::Bridge;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

const SHELL: &str = "os::Shell:main";

fn rig(tag: &str) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut bridge = Bridge::new(peer, NS, Vec::new());
    for _ in 0..30 { bridge.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, bridge)
}

/// run one line and wait (bounded) until the shell's output cell holds `want`
fn say(seat: &mut FakeSeat, b: &mut Bridge, wid: &str, line: &str, want: &str) -> J {
    seat.write(wid, SHELL, "cmd", json!(line));
    let end = Instant::now() + Duration::from_secs(5);
    let r = seat.reader();
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if let Some(v) = cell(&r, SHELL, "out") { if v.as_str().map(|s| s.contains(want)).unwrap_or(false) { return v; } }
        assert!(Instant::now() < end, "the shell never said {want:?} after {line:?}: out = {:?}", cell(&r, SHELL, "out"));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_shell_keeps_its_state_between_lines() {
    let (mut seat, mut b) = rig("sh-state");
    seat.write("w0", SHELL, "cmd", json!("cd /usr && export GL_MARK=kept"));
    say(&mut seat, &mut b, "w1", "echo $GL_MARK:$(pwd)", "kept:/usr");
}

#[test]
fn a_shell_that_died_is_opened_again_by_the_next_write() {
    let (mut seat, mut b) = rig("sh-reopen");
    say(&mut seat, &mut b, "w1", "echo first", "first");
    seat.write("w2", SHELL, "cmd", json!("exit 3"));
    let end = Instant::now() + Duration::from_secs(5);
    let r = seat.reader();
    loop {   // it is seen to be gone
        b.tick(1_000.0).unwrap(); seat.pump();
        if cell(&r, SHELL, "alive") == Some(json!(false)) { break; }
        assert!(Instant::now() < end, "the shell's death was not published");
        std::thread::sleep(Duration::from_millis(20));
    }
    say(&mut seat, &mut b, "w3", "echo back again", "back again");
    assert_eq!(cell(&r, SHELL, "alive"), Some(json!(true)), "a fresh shell is alive");
    assert!(matches!(cell(&r, SHELL, "rc"), None | Some(J::Null)), "the dead shell's exit code is not the fresh shell's: {:?}", cell(&r, SHELL, "rc"));
}

#[test]
fn what_the_shell_said_stays_on_the_cells_until_the_next_line() {
    // a cell is state, not an event: a reader that comes later (a seat rule, a model's next read) still sees the last line's output
    let (mut seat, mut b) = rig("sh-stay");
    say(&mut seat, &mut b, "w1", "echo stays", "stays");
    for _ in 0..20 { b.tick(1_000.0).unwrap(); seat.pump(); std::thread::sleep(Duration::from_millis(10)); }
    let r = seat.reader();
    assert!(cell(&r, SHELL, "out").and_then(|v| v.as_str().map(|s| s.contains("stays"))).unwrap_or(false), "the output was blanked by a later turn: {:?}", cell(&r, SHELL, "out"));
    say(&mut seat, &mut b, "w2", "echo next", "next");
    assert!(!cell(&r, SHELL, "out").unwrap().as_str().unwrap().contains("stays"), "a new line starts a new output");
}
