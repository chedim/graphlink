//! Against a REAL PulseAudio-compatible server (PipeWire's `pipewire-pulse` or PulseAudio), when there is one; it says so and passes when there is none (the Mac this was written on has none).
mod common;
use common::*;
use graphlink_audio::bridge::Bridge;
use graphlink_audio::sound::Pactl;
use serde_json::json;

/// unloads what the test loaded, also when an assertion fails
struct Guard(Bridge);
impl std::ops::Deref for Guard { type Target = Bridge; fn deref(&self) -> &Bridge { &self.0 } }
impl std::ops::DerefMut for Guard { fn deref_mut(&mut self) -> &mut Bridge { &mut self.0 } }
impl Drop for Guard { fn drop(&mut self) { self.0.shutdown(); } }

fn server_there() -> bool { std::process::Command::new("pactl").arg("info").output().map(|o| o.status.success()).unwrap_or(false) }

#[test]
fn a_virtual_speaker_and_a_route_on_a_real_server() {
    if !server_there() { eprintln!("SKIPPED: no PulseAudio-compatible server (`pactl info` fails): nothing here ran against a real server"); return; }
    let mut seat = FakeSeat::start("au-real");
    let sound = Pactl::start("pactl").expect("pactl subscribes");
    let mut b = Guard(Bridge::new(seat.peer(), NS, Box::new(sound)).unwrap());
    for _ in 0..30 { b.tick().unwrap(); seat.pump(); }
    let id = std::process::id();
    let (spk, mic) = (format!("gl-spk-{id}"), format!("gl-mic-{id}"));
    seat.write("w1", &format!("audio::Virtual:{spk}"), "", json!({"cls": "Virtual", "props": {"kind": "speaker", "description": "gl test speaker"}}));
    seat.write("w2", &format!("audio::Virtual:{mic}"), "", json!({"cls": "Virtual", "props": {"kind": "microphone"}}));
    for _ in 0..40 { b.tick().unwrap(); seat.pump(); std::thread::sleep(std::time::Duration::from_millis(25)); }
    assert_eq!(seat.cell(&format!("audio::Virtual:{spk}"), "active"), Some(json!(true)), "{:?}", seat.cell(&format!("audio::Virtual:{spk}"), "error"));
    assert_eq!(seat.cell(&format!("audio::Device:{spk}"), "kind"), Some(json!("sink")));
    seat.write("w3", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": format!("{spk}.monitor"), "to": format!("{mic}-feed")}}));
    for _ in 0..40 { b.tick().unwrap(); seat.pump(); std::thread::sleep(std::time::Duration::from_millis(25)); }
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(true)), "{:?}", seat.cell("audio::Route:r", "error"));
}
