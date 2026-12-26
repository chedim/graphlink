//! A peer exits gracefully: the real program, started on the seat's rings, ends with success and says goodbye when the seat's end is gone.
mod common;
use common::*;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn the_program_ends_with_goodbye_when_the_seat_is_gone() {
    let mut seat = FakeSeat::start("r-exit");
    let mut child = Command::new(env!("CARGO_BIN_EXE_graphlink-render"))
        .args(["serve", "--peer", &seat.name, "--nap-ms", "5"]).args(V2ARGS)
        .stderr(Stdio::piped()).spawn().expect("the program starts");
    let t = Instant::now();
    while !seat.link.is_open() && t.elapsed() < Duration::from_secs(20) { seat.pump(); std::thread::sleep(Duration::from_millis(10)); }
    assert!(seat.link.is_open(), "the peer attached and the link opened");
    drop(seat);
    let t = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() { break s; }
        assert!(t.elapsed() < Duration::from_secs(20), "the peer did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    let mut err = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut err).unwrap();
    assert!(err.contains("goodbye"), "{err}");
}
