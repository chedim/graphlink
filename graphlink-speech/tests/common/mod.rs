//! The fakes the tests of graphlink-speech share: a link that records what is published and answered, and a speaker that plays for the length of the speech.
use graphlink_core::link::Event;
use graphlink_speech::owner::Owner;
use graphlink_speech::play::Player;
use graphlink_speech::synth::Audio;
use serde_json::Value as J;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Link { pub incoming: Vec<Event>, pub replies: Vec<(String, Option<String>)>, pub shown: HashMap<String, HashMap<String, J>>, pub retired: Vec<String> }
#[derive(Clone, Default)]
pub struct FakeOwner(pub Arc<Mutex<Link>>);
impl Owner for FakeOwner {
    fn before(&self) -> u64 { 0 }
    fn poll(&mut self) -> Result<Vec<Event>, String> { Ok(std::mem::take(&mut self.0.lock().unwrap().incoming)) }
    fn reply(&mut self, wid: &str, refused: Option<String>) -> Result<(), String> { self.0.lock().unwrap().replies.push((wid.to_string(), refused)); Ok(()) }
    fn is_open(&self) -> bool { true }
    fn is_closed(&self) -> bool { false }
    fn publish(&mut self, eid: &str, prop: &str, value: &J) -> Result<(), String> { self.0.lock().unwrap().shown.entry(eid.to_string()).or_default().insert(prop.to_string(), value.clone()); Ok(()) }
    fn retire(&mut self, eid: &str) -> Result<(), String> { let mut l = self.0.lock().unwrap(); l.shown.remove(eid); l.retired.push(eid.to_string()); Ok(()) }
    fn nodes(&self) -> Vec<String> { self.0.lock().unwrap().shown.keys().cloned().collect() }
    fn after(&mut self, _seen: u64) -> Result<(), String> { Ok(()) }
}

#[derive(Default)]
pub struct Speaker { pub playing: Option<(f64, f64)>, pub played: Vec<u64>, pub stopped: u32 }
#[derive(Clone, Default)]
pub struct FakePlayer(pub Arc<Mutex<Speaker>>);
impl Player for FakePlayer {
    fn play(&mut self, a: &Audio, now: f64) -> Result<(), String> { let mut s = self.0.lock().unwrap(); assert!(s.playing.is_none(), "one utterance at a time"); s.playing = Some((now, a.duration_ms() as f64 / 1000.0)); s.played.push(a.duration_ms()); Ok(()) }
    fn finished(&mut self, now: f64) -> bool { let mut s = self.0.lock().unwrap(); match s.playing { Some((t, d)) if now >= t + d => { s.playing = None; true } Some(_) => false, None => true } }
    fn stop(&mut self) { let mut s = self.0.lock().unwrap(); s.playing = None; s.stopped += 1; }
}

