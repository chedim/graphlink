//! THE MANUAL SMOKE (`cargo test -p graphlink-render --test smoke -- --ignored`): the real program opens a real window with a box scene for 3 seconds, then ends gracefully when the seat goes. It opens a window on this machine.
mod common;
use common::*;
use serde_json::json;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
#[ignore = "opens a real window for 3 seconds"]
fn a_real_window_for_three_seconds() {
    let mut seat = FakeSeat::start("r-smoke");
    let mut child = Command::new(env!("CARGO_BIN_EXE_graphlink-render")).args(["serve", "--peer", &seat.name, "--nap-ms", "16"]).args(V2ARGS).stderr(Stdio::piped()).spawn().unwrap();
    let t = Instant::now();
    while !seat.link.is_open() && t.elapsed() < Duration::from_secs(20) { seat.pump(); std::thread::sleep(Duration::from_millis(10)); }
    seat.write("a", "render::Camera:c", "", json!({"props": {"mode": "persp", "yaw": 0.6, "pitch": 0.5, "dist": 9, "fov": 0.6, "tx": 0, "ty": 0, "tz": 0, "near": 0.1, "far": 100}}));
    seat.write("b", "render::Node:r", "", json!({"props": {"pos": [0, 0, 0]}}));
    seat.write("c", "render::Node:b", "", json!({"props": {"parent": "render::Node:r", "kind": "box", "pos": [0, 0, 0], "size": [2, 2, 2], "colour": "#3cb4ff"}}));
    seat.write("d", "render::Surface:s", "", json!({"props": {"width": 480, "height": 320, "background": "#101820", "camera": "render::Camera:c", "root": "render::Node:r", "output": "window", "title": "graphlink-render smoke"}}));
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) { seat.pump(); std::thread::sleep(Duration::from_millis(16)); }
    assert_eq!(seat.cell("render::Surface:s", "status"), Some(json!("ok")), "the window opened");
    drop(seat);
    let t = Instant::now();
    let st = loop { if let Some(s) = child.try_wait().unwrap() { break s; } assert!(t.elapsed() < Duration::from_secs(20), "did not end"); std::thread::sleep(Duration::from_millis(20)); };
    assert!(st.success());
    let mut err = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut err).unwrap();
    assert!(err.contains("goodbye"), "{err}");
}
