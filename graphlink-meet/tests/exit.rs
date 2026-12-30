//! The browser the peer started goes with the peer: shut down, or dropped in a panic, no Chrome of its profile is left.
mod common;
use common::*;
use std::time::{Duration, Instant};

fn left(dir: &str) -> usize {
    let o = std::process::Command::new("pgrep").args(["-f", dir]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).lines().count()
}
fn profile(tag: &str) -> String { std::env::temp_dir().join(format!("rust-headless-chrome-profile-gl-{}-{tag}", std::process::id())).to_string_lossy().into_owned() }
fn gone(dir: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while left(dir) > 0 { if Instant::now() > end { return false; } std::thread::sleep(Duration::from_millis(100)); }
    true
}

fn joined(tag: &str, c: String, dir: &str) -> Rig {
    let d = dir.to_string();
    let mut r = Rig::with(tag, c, move |cfg| cfg.profile = Some(d));
    r.join("m");
    assert!(left(dir) > 0, "the test browser is running");
    r
}

#[test]
fn shutdown_leaves_no_browser() {
    let Some(c) = chrome() else { return };
    let dir = profile("shutdown");
    let mut r = joined("exit-shutdown", c, &dir);
    r.b.shutdown();
    let ok = gone(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "a Chrome of {dir} is left after shutdown");
}

#[test]
fn a_dropped_bridge_leaves_no_browser() {
    let Some(c) = chrome() else { return };
    let dir = profile("drop");
    let r = joined("exit-drop", c, &dir);
    drop(r);
    let ok = gone(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "a Chrome of {dir} is left after the bridge was dropped");
}
