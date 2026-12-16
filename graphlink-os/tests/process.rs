//! The writable Process entities (src/proc.rs + src/bridge.rs): the seat launches a program by writing `os::Process:<key>.spawn` (argv only, no shell) and
//! the peer publishes its status/output; a write to anything else is refused.
mod common;
use common::*;
use graphlink_os::bridge::Bridge;
use graphlink_os::proc::Jobs;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn rig(tag: &str) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, Vec::new(), Jobs::new(8, 1500, 30.0));
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b)
}

fn wait(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str, want: J) -> J {
    let end = Instant::now() + Duration::from_secs(8);
    let r = seat.reader();
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if let Some(v) = cell(&r, eid, prop) { if v == want { return v; } }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", cell(&r, eid, prop));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_spawned_process_is_monitored_and_controlled() {
    let (mut seat, mut b) = rig("pr1");
    seat.write("w1", "os::Process:e", "spawn", json!({"id":"1","argv":["/bin/echo","hi"]}));
    wait(&mut seat, &mut b, "os::Process:e", "output", json!("hi\n"));
    wait(&mut seat, &mut b, "os::Process:e", "status", json!("exited"));
    assert_eq!(cell(&seat.reader(), "os::Process:e", "rc"), Some(json!(0)));
    assert_eq!(cell(&seat.reader(), "os::Process:e", "running"), Some(json!(false)));

    seat.write("w2", "os::Process:s", "spawn", json!({"id":"2","argv":["/bin/sleep","30"]}));
    wait(&mut seat, &mut b, "os::Process:s", "status", json!("running"));
    seat.write("w3", "os::Process:s", "stop", json!({"id":"3"}));
    wait(&mut seat, &mut b, "os::Process:s", "status", json!("stopped"));
}

#[test]
fn a_string_shell_line_is_refused() {
    let (mut seat, mut b) = rig("pr2");
    seat.write("w1", "os::Process:x", "spawn", json!({"id":"1","cmd":"echo hi"}));
    // the refusal goes back as a Res; the seat's pump records it, and no Process node is born
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(cell(&seat.reader(), "os::Process:x", "status").is_none(), "a shell string spawns nothing");
}
