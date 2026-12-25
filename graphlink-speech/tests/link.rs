//! The peer over the shared-memory link, as the seat plays it (the entity protocol itself is in `protocol.rs`, on a fake link): `About:main` reaches the seat's reading of the cells,
//! a write the peer does not take is refused, and the peer's end of the rings going ends it.
mod common;
mod seat;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use graphlink_speech::bridge::{Config, Speech};
use graphlink_speech::synth::{Audio, Synth};
use seat::*;
use serde_json::json;

struct Silent;
impl Synth for Silent {
    fn voices(&self) -> Vec<String> { vec!["alpha".into()] }
    fn synth(&mut self, text: &str, _voice: &str, _rate: Option<f64>, _pitch: Option<f64>) -> Result<Audio, String> { Ok(Audio { samples: vec![0.0; text.chars().count()], rate: 1000 }) }
}

#[test]
fn the_about_text_and_the_refusal_of_a_foreign_write_cross_the_shared_memory_link() {
    let mut s = FakeSeat::start("sp");
    let mut speech = Speech::new(Box::new(s.peer()), Box::new(Silent), Box::new(common::FakePlayer::default()), Config { ns: NS.into(), keep: 5, max_chars: None });
    for _ in 0..30 { speech.tick(1.0).unwrap(); s.pump(); }
    let text = cell(&s.reader(), "speech::About:main", "text").expect("the text reaches the seat");
    assert!(text.as_str().unwrap().contains("alpha"));
    s.write("w1", "speech::Mic:main", "muted", json!(true));
    for _ in 0..10 { speech.tick(1.0).unwrap(); s.pump(); }
    let verdict = s.events.iter().find_map(|e| if let Event::Op(Op::Res { wid, refused }) = e { (wid == "w1").then(|| refused.clone()) } else { None });
    assert!(matches!(verdict, Some(Some(_))), "{verdict:?}");
}
