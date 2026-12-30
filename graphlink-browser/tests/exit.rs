//! A browser the peer started goes with the peer: however the bridge ends (its shutdown, or dropped in a panic), no Chrome of its profile is left.
mod common;
use common::*;
use graphlink_browser::bridge::Bridge;
use graphlink_browser::page::Host;
use serde_json::json;
use std::time::{Duration, Instant};

/// Processes whose command line names this profile directory (the browser and its helpers).
fn left(dir: &str) -> usize {
    let o = std::process::Command::new("pgrep").args(["-f", dir]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).lines().count()
}

fn rig(tag: &str, chrome: String, dir: &str) -> Rig {
    let mut seat = FakeSeat::start(tag);
    let host = Host::with(Some(chrome), Some(dir.to_string()), false);
    let mut b = Bridge::with_host(seat.peer(), NS, host);
    for _ in 0..30 { b.tick(0.0).unwrap(); seat.pump(); }
    Rig { seat, b }
}

fn profile(tag: &str) -> String { std::env::temp_dir().join(format!("rust-headless-chrome-profile-gl-{}-{tag}", std::process::id())).to_string_lossy().into_owned() }

fn gone(dir: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while left(dir) > 0 { if Instant::now() > end { return false; } std::thread::sleep(Duration::from_millis(100)); }
    true
}

#[test]
fn shutdown_leaves_no_browser() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let dir = profile("shutdown");
    let mut r = rig("exit-shutdown", c, &dir);
    r.open("a", &format!("{base}/one"));
    assert!(left(&dir) > 0, "the test browser is running");
    r.b.shutdown();
    let ok = gone(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "a Chrome of {dir} is left after shutdown");
}

#[test]
fn a_dropped_bridge_leaves_no_browser() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let dir = profile("drop");
    let mut r = rig("exit-drop", c, &dir);
    r.open("a", &format!("{base}/one"));
    r.write("Page:a", json!({"url": format!("{base}/two")}));
    assert!(left(&dir) > 0, "the test browser is running");
    drop(r);
    let ok = gone(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "a Chrome of {dir} is left after the bridge was dropped");
}
