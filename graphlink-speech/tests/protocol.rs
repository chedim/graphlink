//! The entity protocol of graphlink-speech (docs/speech-peer.md, "Tests"): the bridge on a fake link, with a fake engine and a fake speaker. No model, no speaker.
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use graphlink_speech::bridge::{Config, Speech};
use graphlink_speech::synth::{Audio, Synth};
use serde_json::{json, Value as J};
use std::sync::{Arc, Mutex};

mod common;
use common::{FakeOwner, FakePlayer, Link, Speaker};

/// speech of one millisecond a character; the voice `broken` has a model file that is missing
struct FakeSynth { made: Arc<Mutex<Vec<String>>> }
impl Synth for FakeSynth {
    fn voices(&self) -> Vec<String> { vec!["alpha".into(), "beta".into(), "broken".into()] }
    fn synth(&mut self, text: &str, voice: &str, _rate: Option<f64>, _pitch: Option<f64>) -> Result<Audio, String> {
        if voice == "broken" { return Err("the model file ~/tts_models/broken.onnx is missing".into()); }
        self.made.lock().unwrap().push(text.to_string());
        Ok(Audio { samples: vec![0.0; text.chars().count()], rate: 1000 })
    }
}

struct Rig { speech: Speech, link: Arc<Mutex<Link>>, speaker: Arc<Mutex<Speaker>>, made: Arc<Mutex<Vec<String>>>, n: u32 }
impl Rig {
    fn new(keep: usize, max_chars: Option<usize>) -> Rig {
        let (owner, player, made) = (FakeOwner::default(), FakePlayer::default(), Arc::new(Mutex::new(vec![])));
        let (link, speaker) = (owner.0.clone(), player.0.clone());
        let speech = Speech::new(Box::new(owner), Box::new(FakeSynth { made: made.clone() }), Box::new(player), Config { ns: "speech".into(), keep, max_chars });
        Rig { speech, link, speaker, made, n: 0 }
    }
    fn write(&mut self, id: &str, prop: &str, value: J) -> String { self.n += 1; let wid = format!("w{}", self.n); self.link.lock().unwrap().incoming.push(Event::Op(Op::Wr { wid: wid.clone(), id: id.into(), prop: prop.into(), value })); wid }
    fn batch(&mut self, writes: &[(&str, &str, J)]) -> String { self.n += 1; let wid = format!("w{}", self.n); self.link.lock().unwrap().incoming.push(Event::Op(Op::WrBatch { wid: wid.clone(), writes: writes.iter().map(|(i, p, v)| (i.to_string(), p.to_string(), v.clone())).collect() })); wid }
    fn create(&mut self, key: &str, props: J) -> String { self.write(&format!("speech::Say:{key}"), "", json!({"props": props})) }
    fn delete(&mut self, key: &str) -> String { self.write(&format!("speech::Say:{key}"), "", J::Null) }
    fn tick(&mut self, now: f64) { self.speech.tick(now).unwrap(); }
    fn verdict(&self, wid: &str) -> Option<String> { self.link.lock().unwrap().replies.iter().find(|(w, _)| w == wid).unwrap_or_else(|| panic!("write {wid} was not answered")).1.clone() }
    fn prop(&self, key: &str, prop: &str) -> Option<J> { self.link.lock().unwrap().shown.get(&format!("speech::Say:{key}")).and_then(|p| p.get(prop)).cloned() }
    fn state(&self, key: &str) -> String { self.prop(key, "state").and_then(|s| s.as_str().map(String::from)).unwrap_or_else(|| "(none)".into()) }
}

#[test]
fn a_created_say_speaks_and_is_done_when_the_speaker_has_finished() {
    let mut r = Rig::new(20, None);
    let w = r.create("hello", json!({"text": "hello there", "voice": "alpha"}));
    r.tick(100.0);
    assert_eq!(r.verdict(&w), None, "the creation is accepted");
    assert_eq!(r.state("hello"), "speaking");
    assert_eq!(r.prop("hello", "duration_ms"), Some(json!(11)), "the length of the speech: a millisecond a character");
    assert_eq!(r.prop("hello", "reason"), Some(J::Null));
    r.tick(100.005);
    assert_eq!(r.state("hello"), "speaking", "still speaking before its length has passed");
    r.tick(100.02);
    assert_eq!(r.state("hello"), "done");
}

#[test]
fn two_says_speak_in_the_order_they_were_taken_never_together() {
    let mut r = Rig::new(20, None);
    r.create("first", json!({"text": "aaaaaaaaaa", "voice": "alpha"}));
    r.create("second", json!({"text": "bbbb", "voice": "beta"}));
    r.tick(10.0);
    assert_eq!((r.state("first"), r.state("second")), ("speaking".into(), "queued".into()));
    r.tick(10.011);
    assert_eq!((r.state("first"), r.state("second")), ("done".into(), "speaking".into()));
    r.tick(10.02);
    assert_eq!(r.state("second"), "done");
    assert_eq!(*r.made.lock().unwrap(), vec!["aaaaaaaaaa".to_string(), "bbbb".to_string()]);
}

#[test]
fn an_unknown_voice_and_a_missing_model_fail_the_say_with_the_reason_and_the_next_one_still_speaks() {
    let mut r = Rig::new(20, None);
    let w1 = r.create("nobody", json!({"text": "hi", "voice": "gamma"}));
    r.create("nomodel", json!({"text": "hi", "voice": "broken"}));
    r.create("fine", json!({"text": "hi", "voice": "beta"}));
    r.tick(5.0);
    assert_eq!(r.verdict(&w1), None, "an unknown voice is not a refusal of the write: the result is on the entity");
    assert_eq!(r.state("nobody"), "failed");
    let why = r.prop("nobody", "reason").unwrap().as_str().unwrap().to_string();
    assert!(why.contains("gamma") && why.contains("alpha") && why.contains("beta"), "the reason names the voice and the voices there are: {why}");
    assert_eq!(r.state("nomodel"), "failed");
    assert!(r.prop("nomodel", "reason").unwrap().as_str().unwrap().contains("broken.onnx"), "the reason names the missing file");
    assert_eq!(r.state("fine"), "speaking", "a failed say never takes the peer down");
}

#[test]
fn deleting_a_say_stops_what_is_speaking_and_a_queued_one_never_plays() {
    let mut r = Rig::new(20, None);
    r.create("long", json!({"text": "a long sentence here", "voice": "alpha"}));
    r.create("queued", json!({"text": "never", "voice": "alpha"}));
    r.tick(1.0);
    assert_eq!(r.state("long"), "speaking");
    r.delete("long");
    r.tick(1.001);
    assert_eq!(r.speaker.lock().unwrap().stopped, 1, "the playback ended at once");
    assert!(r.link.lock().unwrap().retired.contains(&"speech::Say:long".to_string()));
    assert_eq!(r.state("queued"), "speaking", "the next one speaks");
    r.delete("queued");
    r.create("later", json!({"text": "x", "voice": "alpha"}));
    r.tick(1.002);
    assert_eq!(r.speaker.lock().unwrap().stopped, 2, "the one that was speaking was stopped too");
}

#[test]
fn a_queued_say_that_is_deleted_before_its_turn_never_plays() {
    let mut r = Rig::new(20, None);
    r.create("one", json!({"text": "aaaaaaaaaa", "voice": "alpha"}));
    r.create("two", json!({"text": "never", "voice": "alpha"}));
    r.tick(1.0);
    r.delete("two");
    r.tick(1.02);
    r.tick(1.03);
    assert_eq!(*r.made.lock().unwrap(), vec!["aaaaaaaaaa".to_string()], "the deleted one was never made nor played");
    assert_eq!(r.speaker.lock().unwrap().played, vec![10]);
}

#[test]
fn what_cannot_be_written_is_refused_with_its_reason() {
    let mut r = Rig::new(20, None);
    r.create("one", json!({"text": "aaaaaaaaaa", "voice": "alpha"}));
    r.tick(1.0);
    let cases = [
        (r.write("speech::Say:one", "text", json!("other")), "one-shot"),
        (r.create("one", json!({"text": "again", "voice": "alpha"})), "exists"),
        (r.create("notext", json!({"voice": "alpha"})), "text"),
        (r.create("novoice", json!({"text": "x"})), "voice"),
        (r.create("numtext", json!({"text": 5, "voice": "alpha"})), "text"),
        (r.create("badrate", json!({"text": "x", "voice": "alpha", "rate": "fast"})), "rate"),
        (r.write("speech::Mic:main", "muted", json!(true)), "only"),
        (r.write("speech::Say:ghost", "state", json!("done")), "create"),
    ];
    r.tick(1.001);
    for (wid, word) in cases { let v = r.verdict(&wid).unwrap_or_else(|| panic!("{wid} was accepted, it should name {word}")); assert!(v.contains(word), "{v:?} should say {word}"); }
    assert_eq!(r.state("one"), "speaking", "the refused writes changed nothing");
    assert_eq!(r.state("notext"), "(none)");
}

#[test]
fn the_longest_text_is_the_owners_number_and_without_it_nothing_is_refused_for_its_length() {
    let mut r = Rig::new(20, Some(10));
    let long = r.create("long", json!({"text": "this is longer than ten", "voice": "alpha"}));
    let fits = r.create("fits", json!({"text": "short", "voice": "alpha"}));
    r.tick(1.0);
    assert!(r.verdict(&long).unwrap().contains("10"), "the refusal names the number");
    assert_eq!(r.verdict(&fits), None);
    let mut free = Rig::new(20, None);
    let w = free.create("long", json!({"text": "x".repeat(5000), "voice": "alpha"}));
    free.tick(1.0);
    assert_eq!(free.verdict(&w), None, "no limit of its own");
}

#[test]
fn the_about_text_is_published_with_the_voices() {
    let r = Rig::new(20, None);
    let l = r.link.lock().unwrap();
    let about = l.shown.get("speech::About:main").expect("About:main is published at the start");
    assert!(about.get("doc").and_then(|d| d.as_str()).is_some_and(|d| !d.is_empty()));
    let text = about.get("text").and_then(|t| t.as_str()).expect("text");
    for v in ["alpha", "beta", "broken"] { assert!(text.contains(v), "the voices are in the text: {v}"); }
    assert!(text.contains("speech::Say:"), "the text says how to ask");
}

#[test]
fn only_the_newest_finished_says_remain() {
    let mut r = Rig::new(2, None);
    for i in 0..4 { r.create(&format!("s{i}"), json!({"text": "a", "voice": "alpha"})); }
    for i in 0..10 { r.tick(1.0 + i as f64 * 0.01); }
    assert_eq!(r.state("s3"), "done");
    assert_eq!(r.state("s2"), "done");
    assert_eq!(r.state("s1"), "(none)", "older finished ones are retired");
    assert_eq!(r.state("s0"), "(none)");
    assert!(r.link.lock().unwrap().retired.contains(&"speech::#meta:Say:s0".to_string()), "with their names");
}

#[test]
fn a_speaker_that_ends_with_a_failure_makes_the_say_failed_with_its_reason() {
    struct Busy(bool);
    impl graphlink_speech::play::Player for Busy {
        fn play(&mut self, _: &Audio, _: f64) -> Result<(), String> { self.0 = true; Ok(()) }
        fn finished(&mut self, _: f64) -> bool { self.0 }
        fn failure(&mut self) -> Option<String> { Some("aplay: Device or resource busy".into()) }
        fn stop(&mut self) {}
    }
    let (owner, made) = (FakeOwner::default(), Arc::new(Mutex::new(vec![])));
    let link = owner.0.clone();
    let mut speech = Speech::new(Box::new(owner), Box::new(FakeSynth { made }), Box::new(Busy(false)), Config { ns: "speech".into(), keep: 20, max_chars: None });
    link.lock().unwrap().incoming.push(Event::Op(Op::Wr { wid: "w1".into(), id: "speech::Say:x".into(), prop: "".into(), value: json!({"props": {"text": "hi", "voice": "alpha"}}) }));
    speech.tick(1.0).unwrap();
    speech.tick(1.1).unwrap();
    let l = link.lock().unwrap();
    assert_eq!(l.shown["speech::Say:x"]["state"], json!("failed"));
    assert!(l.shown["speech::Say:x"]["reason"].as_str().unwrap().contains("busy"));
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`: one write per prop, no `{props}` create): the Say is made once, when the writes are over.
#[test]
fn a_say_made_by_writing_its_props_one_by_one_is_made_after_the_last_write_and_speaks() {
    let mut r = Rig::new(20, None);
    let (w1, w2, w3) = (r.write("speech::Say:pp", "text", json!("hello")), r.write("speech::Say:pp", "voice", json!("alpha")), r.write("speech::Say:pp", "rate", json!(1.5)));
    r.tick(100.0);
    r.tick(100.0);
    for w in [&w1, &w2, &w3] { assert_eq!(r.verdict(w), None, "{w} was accepted"); }
    assert_eq!(r.state("pp"), "speaking");
    assert_eq!((r.prop("pp", "text"), r.prop("pp", "voice"), r.prop("pp", "rate")), (Some(json!("hello")), Some(json!("alpha")), Some(json!(1.5))));
    let late = r.write("speech::Say:pp", "text", json!("again"));
    r.tick(100.0);
    assert!(r.verdict(&late).is_some(), "a Say that is made is one-shot: a write to it is refused");
}

#[test]
fn a_say_written_without_a_voice_is_made_as_failed_not_silence() {
    let mut r = Rig::new(20, None);
    r.write("speech::Say:nv", "text", json!("hello"));
    r.tick(100.0);
    r.tick(100.0);
    assert_eq!(r.state("nv"), "failed");
    assert!(r.prop("nv", "reason").unwrap().to_string().contains("voice"));
}

/// The seat sends the writes of one setter run as ONE batch: the Say is made with all its props, one verdict.
#[test]
fn a_say_sent_as_one_batch_speaks_with_one_verdict() {
    let mut r = Rig::new(20, None);
    let w = r.batch(&[("speech::Say:bb", "text", json!("hello")), ("speech::Say:bb", "voice", json!("alpha")), ("speech::Say:bb", "rate", json!(1.5))]);
    r.tick(100.0);
    r.tick(100.0);
    assert_eq!(r.verdict(&w), None);
    assert_eq!(r.state("bb"), "speaking");
    assert_eq!((r.prop("bb", "text"), r.prop("bb", "voice"), r.prop("bb", "rate")), (Some(json!("hello")), Some(json!("alpha")), Some(json!(1.5))));
}

#[test]
fn a_refused_batch_makes_no_say() {
    let mut r = Rig::new(20, None);
    let w = r.batch(&[("speech::Say:rr", "text", json!("hello")), ("speech::Say:rr", "voice", json!("alpha")), ("speech::Nothing:x", "a", json!(1))]);
    r.tick(100.0);
    r.tick(100.0);
    assert!(r.verdict(&w).is_some());
    assert_eq!(r.state("rr"), "(none)", "the Say the refused batch began is not made");
}
