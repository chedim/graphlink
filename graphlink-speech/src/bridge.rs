//! The entities of the peer (docs/speech-peer.md): `Say:<key>`, which the seat creates and the peer speaks, and `About:main`.
use crate::engine::{Engine, Inline};
use crate::play::Player;
use crate::synth::Synth;
use graphlink_core::draft::Drafts;
use graphlink_core::batch;
use crate::owner::Owner;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, VecDeque};

/// The owner's choices: the namespace, how many finished `Say` entities stay, and the longest `text` (none: no limit of the peer's own).
pub struct Config { pub ns: String, pub keep: usize, pub max_chars: Option<usize> }

#[derive(Clone, Copy, PartialEq)]
enum State { Queued, Speaking, Done, Failed }

impl State {
    fn word(self) -> &'static str { match self { State::Queued => "queued", State::Speaking => "speaking", State::Done => "done", State::Failed => "failed" } }
}

struct Say { seq: u64, text: String, voice: String, rate: Option<f64>, pitch: Option<f64>, state: State, reason: Option<String>, duration_ms: Option<u64> }

pub struct Speech {
    owner: Box<dyn Owner>,
    engine: Box<dyn Engine>,
    player: Box<dyn Player>,
    cfg: Config,
    voices: Vec<String>,
    says: BTreeMap<String, Say>,
    next: u64,
    /// the key of the `Say` being made or spoken
    current: Option<String>,
    /// the keys of the `Say` entities that ended, oldest first
    ended: VecDeque<String>,
    /// the `Say` entities the seat is making prop by prop (its door writes `text`, then `voice`, ...): made when a turn passes with no write to them
    drafts: Drafts,
}

const ABOUT_DOC: &str = "the speaker of the room: it says a text in one of its voices";

impl Speech {
    /// The speech is made in the turn (the tests with a fake engine).
    pub fn new(owner: Box<dyn Owner>, synth: Box<dyn Synth>, player: Box<dyn Player>, cfg: Config) -> Speech { Speech::with_engine(owner, Box::new(Inline::new(synth)), player, cfg) }

    pub fn with_engine(owner: Box<dyn Owner>, engine: Box<dyn Engine>, player: Box<dyn Player>, cfg: Config) -> Speech {
        let voices = engine.voices();
        let mut s = Speech { owner, engine, player, cfg, voices, says: BTreeMap::new(), next: 0, current: None, ended: VecDeque::new(), drafts: Drafts::new() };
        s.show_about();
        s
    }

    pub fn is_closed(&self) -> bool { self.owner.is_closed() }

    /// One turn at the clock `now` (epoch seconds): the writes the seat forwarded, then what is speaking is looked at and the next one starts.
    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let events = self.owner.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, Speech::made, Speech::apply, Speech::discard);
                self.owner.reply(w.wid(), refused)?;
            }
        }
        self.make_drafts();
        self.advance(now);
        if let Err(e) = self.owner.drive() { eprintln!("graphlink-speech: {e}"); }
        Ok(())
    }

    fn eid(&self, key: &str) -> String { format!("{}::Say:{key}", self.cfg.ns) }
    fn meta_eid(&self, key: &str) -> String { format!("{}::#meta:Say:{key}", self.cfg.ns) }

    fn put(&mut self, id: &str, prop: &str, v: &J) { if let Err(e) = self.owner.publish(id, prop, v) { eprintln!("graphlink-speech: cannot publish {id}.{prop} yet: {e}"); } }

    fn show_about(&mut self) {
        let ns = self.cfg.ns.clone();
        let text = format!("This peer speaks. To say something create {ns}::Say:<key> with {{\"text\": \"...\", \"voice\": \"<one of: {}>\"}}, where <key> is a new name of yours; optional: rate and pitch (numbers, 1 is the voice's own). \
It speaks as soon as the ones before it are done, one at a time. Read how it went on the entity: state (queued, speaking, done, failed), reason (why, when it failed), duration_ms. Delete the entity to stop it. \
A Say is one-shot: to say something else create a new key.", self.voices.join(", "));
        let id = format!("{ns}::About:main");
        self.put(&id, "doc", &json!(ABOUT_DOC));
        self.put(&id, "text", &json!(text));
    }

    fn show(&mut self, key: &str) {
        let Some(s) = self.says.get(key) else { return };
        let props: Vec<(&str, J)> = vec![("text", json!(s.text)), ("voice", json!(s.voice)), ("rate", json!(s.rate)), ("pitch", json!(s.pitch)),
            ("state", json!(s.state.word())), ("reason", json!(s.reason)), ("duration_ms", json!(s.duration_ms))];
        let (id, meta_id) = (self.eid(key), self.meta_eid(key));
        for (k, v) in &props { self.put(&id, k, v); }
        self.put(&meta_id, "meta", &json!({"class": "Say", "parents": ["Say"], "properties": props.iter().map(|(k, _)| *k).collect::<Vec<_>>(), "getters": [], "setters": []}));
    }

    /// A Say of this id is there (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool { id.strip_prefix(&format!("{}::Say:", self.cfg.ns)).is_none_or(|k| self.says.contains_key(k)) }

    /// A refused batch takes back the Say it began: it is not made, and it does not speak.
    fn discard(&mut self, id: &str) { self.apply(id, "", &J::Null); }

    /// One edit of the graph. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let Some(key) = id.strip_prefix(&format!("{}::Say:", self.cfg.ns)).filter(|k| !k.is_empty()).map(String::from) else {
            return Some(format!("{id}: only {}::Say:<key> can be written (create it with `text` and `voice`)", self.cfg.ns));
        };
        match (prop, value) {
            ("", J::Null) => { self.drafts.forget(&key); self.remove(&key); None }
            ("", v) => self.create(id, &key, v.get("props").and_then(|p| p.as_object())),
            _ if self.says.contains_key(&key) => Some(format!("{id}.{prop} is not writable: a Say is one-shot (create a new key to say something else, or delete this one to stop it)")),
            // written prop by prop (the seat's door makes an entity so): kept, the Say is made when the writes are over
            (p @ ("text" | "voice" | "rate" | "pitch"), v) => { self.drafts.write(&key, p, v); None }
            _ => Some(format!("no Say {key}: create {id} first, with `text` and `voice`")),
        }
    }

    /// The Say entities written prop by prop in an earlier turn and not since are made now, once, with what was written; one that cannot be made exists, `failed`, with the reason (a refusal cannot be said any more).
    fn make_drafts(&mut self) {
        for (key, props) in self.drafts.ready() {
            let id = self.eid(&key);
            if let Some(why) = self.create(&id, &key, Some(&props)) {
                let why = why.strip_prefix("refused: ").unwrap_or(&why).to_string();
                self.next += 1;
                self.says.insert(key.clone(), Say { seq: self.next, text: String::new(), voice: String::new(), rate: None, pitch: None, state: State::Failed, reason: Some(why), duration_ms: None });
                self.ended.push_back(key.clone());
                self.show(&key);
            }
        }
    }

    fn create(&mut self, id: &str, key: &str, props: Option<&serde_json::Map<String, J>>) -> Option<String> {
        if self.says.contains_key(key) { return Some(format!("{id} exists already: a Say is one-shot (create a new key, or delete this one)")); }
        let text = props.and_then(|p| p.get("text")).and_then(|t| t.as_str()).filter(|t| !t.is_empty());
        let Some(text) = text else { return Some(format!("refused: {id} needs `text`, the words to say (a text that is not empty)")) };
        let voice = props.and_then(|p| p.get("voice")).and_then(|t| t.as_str()).filter(|t| !t.is_empty());
        let Some(voice) = voice else { return Some(format!("refused: {id} needs `voice`, one of: {}", self.voices.join(", "))) };
        let number = |name: &str| -> Result<Option<f64>, String> {
            match props.and_then(|p| p.get(name)) { None | Some(J::Null) => Ok(None), Some(n) => n.as_f64().map(Some).ok_or_else(|| format!("refused: {id}.{name} is a number (1 is the voice's own)")) }
        };
        let (rate, pitch) = match (number("rate"), number("pitch")) { (Ok(r), Ok(p)) => (r, p), (Err(why), _) | (_, Err(why)) => return Some(why) };
        if let Some(max) = self.cfg.max_chars { let n = text.chars().count(); if n > max { return Some(format!("refused: {id}.text is {n} characters; the owner's longest is {max}")); } }
        self.next += 1;
        self.says.insert(key.to_string(), Say { seq: self.next, text: text.to_string(), voice: voice.to_string(), rate, pitch, state: State::Queued, reason: None, duration_ms: None });
        self.show(key);
        None
    }

    /// The entity is removed from the graph: what it was saying stops, and a queued one never speaks.
    fn remove(&mut self, key: &str) {
        let Some(gone) = self.says.remove(key) else { return };
        if self.current.as_deref() == Some(key) { if gone.state == State::Speaking { self.player.stop(); } self.current = None; }
        self.ended.retain(|k| k != key);
        self.forget(key);
    }

    fn forget(&mut self, key: &str) {
        for g in [self.eid(key), self.meta_eid(key)] { if let Err(e) = self.owner.retire(&g) { eprintln!("graphlink-speech: cannot retire {g}: {e}"); } }
    }

    fn end(&mut self, key: &str, state: State, reason: Option<String>) {
        if let Some(s) = self.says.get_mut(key) { s.state = state; s.reason = reason; }
        self.ended.push_back(key.to_string());
        self.show(key);
    }

    fn advance(&mut self, now: f64) {
        loop {
            let Some(key) = self.current.clone() else {
                let Some(next) = self.says.iter().filter(|(_, s)| s.state == State::Queued).min_by_key(|(_, s)| s.seq).map(|(k, _)| k.clone()) else { break };
                self.start(&next);
                continue;
            };
            let Some(seq) = self.says.get(&key).map(|s| s.seq) else { self.current = None; continue };
            if self.says[&key].state == State::Speaking {
                if !self.player.finished(now) { break }
                self.current = None;
                match self.player.failure() { Some(why) => self.end(&key, State::Failed, Some(why)), None => self.end(&key, State::Done, None) }
            } else {
                // being made: the speech of a deleted Say that comes back is dropped
                let Some((job, made)) = self.engine.ready() else { break };
                if job != seq { continue }
                match made.and_then(|a| self.player.play(&a, now).map(|_| a)) {
                    Ok(audio) => { if let Some(s) = self.says.get_mut(&key) { s.state = State::Speaking; s.duration_ms = Some(audio.duration_ms()); } self.show(&key); }
                    Err(why) => { self.current = None; self.end(&key, State::Failed, Some(why)); }
                }
            }
        }
        while self.ended.len() > self.cfg.keep { if let Some(old) = self.ended.pop_front() { self.says.remove(&old); self.forget(&old); } }
    }

    /// Asks the engine for the speech of a queued `Say`; a voice that is not there ends it `failed`, with the reason on the entity.
    fn start(&mut self, key: &str) {
        let Some(s) = self.says.get(key) else { return };
        let (seq, text, voice, rate, pitch) = (s.seq, s.text.clone(), s.voice.clone(), s.rate, s.pitch);
        if !self.voices.contains(&voice) { return self.end(key, State::Failed, Some(format!("no voice {voice}: the voices are {}", self.voices.join(", ")))); }
        self.engine.start(seq, &text, &voice, rate, pitch);
        self.current = Some(key.to_string());
    }
}
