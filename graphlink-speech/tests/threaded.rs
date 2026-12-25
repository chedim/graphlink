//! Synthesis on a thread of its own (docs/speech-peer.md, "Tests"): the turn is not held while an engine works, a deleted Say never plays, the order is kept.
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use graphlink_speech::bridge::{Config, Speech};
use graphlink_speech::engine::Threaded;
use graphlink_speech::synth::{Audio, Synth};
use serde_json::{json, Value as J};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod common;
use common::{FakeOwner, FakePlayer, Link, Speaker};

/// an engine that takes `ms` to make the speech (a millisecond a character)
struct SlowSynth { ms: u64, made: Arc<Mutex<Vec<String>>> }
impl Synth for SlowSynth {
    fn voices(&self) -> Vec<String> { vec!["alpha".into()] }
    fn synth(&mut self, text: &str, _voice: &str, _rate: Option<f64>, _pitch: Option<f64>) -> Result<Audio, String> {
        std::thread::sleep(Duration::from_millis(self.ms));
        self.made.lock().unwrap().push(text.to_string());
        Ok(Audio { samples: vec![0.0; text.chars().count()], rate: 1000 })
    }
}

struct Rig { speech: Speech, link: Arc<Mutex<Link>>, speaker: Arc<Mutex<Speaker>>, made: Arc<Mutex<Vec<String>>>, n: u32, now: f64 }
impl Rig {
    fn new(ms: u64) -> Rig {
        let (owner, player, made) = (FakeOwner::default(), FakePlayer::default(), Arc::new(Mutex::new(vec![])));
        let (link, speaker) = (owner.0.clone(), player.0.clone());
        let engine = Threaded::new(Box::new(SlowSynth { ms, made: made.clone() }));
        let speech = Speech::with_engine(Box::new(owner), Box::new(engine), Box::new(player), Config { ns: "speech".into(), keep: 20, max_chars: None });
        Rig { speech, link, speaker, made, n: 0, now: 100.0 }
    }
    fn write(&mut self, id: &str, value: J) -> String { self.n += 1; let wid = format!("w{}", self.n); self.link.lock().unwrap().incoming.push(Event::Op(Op::Wr { wid: wid.clone(), id: id.into(), prop: "".into(), value })); wid }
    fn create(&mut self, key: &str, text: &str) -> String { self.write(&format!("speech::Say:{key}"), json!({"props": {"text": text, "voice": "alpha"}})) }
    fn delete(&mut self, key: &str) { self.write(&format!("speech::Say:{key}"), J::Null); }
    fn tick(&mut self) { self.now += 0.001; self.speech.tick(self.now).unwrap(); }
    fn state(&self, key: &str) -> String { self.link.lock().unwrap().shown.get(&format!("speech::Say:{key}")).and_then(|p| p.get("state")).and_then(|s| s.as_str().map(String::from)).unwrap_or_else(|| "(none)".into()) }
    /// ticks until `done(self)` or two seconds have passed
    fn until(&mut self, done: impl Fn(&Rig) -> bool) { let end = Instant::now() + Duration::from_secs(2); while !done(self) && Instant::now() < end { self.tick(); std::thread::sleep(Duration::from_millis(10)); } }
}

#[test]
fn a_slow_synthesis_does_not_hold_the_turn() {
    let mut r = Rig::new(400);
    let w = r.create("one", "abc");
    let t = Instant::now();
    r.tick();
    assert!(t.elapsed() < Duration::from_millis(150), "the turn took {:?} while the engine works", t.elapsed());
    assert_eq!(r.state("one"), "queued", "not speaking before the speech is made");
    let second = r.create("two", "defg");
    r.tick();
    let l = r.link.lock().unwrap();
    assert_eq!(l.replies.iter().find(|(x, _)| *x == w).unwrap().1, None);
    assert_eq!(l.replies.iter().find(|(x, _)| *x == second).unwrap().1, None, "a write is answered while the engine works");
    drop(l);
    r.until(|r| r.state("one") == "speaking");
    assert_eq!(r.state("one"), "speaking");
    assert_eq!(r.link.lock().unwrap().shown["speech::Say:one"]["duration_ms"], json!(3));
}

#[test]
fn a_say_deleted_while_it_is_being_made_never_plays() {
    let mut r = Rig::new(300);
    r.create("one", "abc");
    r.create("two", "defgh");
    r.tick();
    r.delete("one");
    r.tick();
    r.until(|r| r.state("two") == "speaking");
    assert_eq!(r.state("two"), "speaking", "the next one speaks");
    let sp = r.speaker.lock().unwrap();
    assert_eq!(sp.played, vec![5], "only the one that was not deleted was played");
    assert_eq!(sp.stopped, 0, "nothing was playing when the first was deleted: nothing to stop");
}

#[test]
fn the_order_the_says_were_taken_is_kept_with_the_engine_on_a_thread() {
    let mut r = Rig::new(30);
    r.create("a", "aa"); r.create("b", "bbbb"); r.create("c", "cccccc");
    r.until(|r| r.state("c") == "done");
    assert_eq!((r.state("a"), r.state("b"), r.state("c")), ("done".into(), "done".into(), "done".into()));
    assert_eq!(*r.made.lock().unwrap(), vec!["aa".to_string(), "bbbb".to_string(), "cccccc".to_string()]);
    assert_eq!(r.speaker.lock().unwrap().played, vec![2, 4, 6]);
}
