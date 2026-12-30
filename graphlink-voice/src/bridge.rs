//! The entities of the peer (docs/voice-peer.md): `Mic:main` (the state and the hard mute the seat writes) and the last utterances.
use graphlink_core::batch;
use crate::peer::Peer;
use serde_json::{json, Value as J};
use std::collections::VecDeque;

pub struct Bridge {
    owner: Peer,
    ns: String,
    keep: usize,
    muted: bool,
    error: Option<String>,
    ids: VecDeque<String>,
    last_n: u64,
}

/// The ids to retire: the oldest ones, so that `keep` remain. `ids` is left with what remains.
pub fn to_retire(ids: &mut VecDeque<String>, keep: usize) -> Vec<String> {
    let mut gone = vec![];
    while ids.len() > keep { if let Some(id) = ids.pop_front() { gone.push(id); } }
    gone
}

impl Bridge {
    pub fn new(owner: Peer, ns: &str, keep: usize) -> Bridge {
        let mut b = Bridge { owner, ns: ns.to_string(), keep, muted: true, error: None, ids: VecDeque::new(), last_n: 0 };
        b.show_mic();
        b
    }

    pub fn muted(&self) -> bool { self.muted }

    fn mic_id(&self) -> String { format!("{}::Mic:main", self.ns) }

    fn put(&mut self, id: &str, prop: &str, v: &J) { if let Err(e) = self.owner.publish(id, prop, v) { eprintln!("graphlink-voice: cannot publish {id}.{prop} yet: {e}"); } }

    fn meta(&mut self, id: &str, class: &str, props: &[&str], setters: J) {
        let meta_id = format!("{}::#meta:{}", self.ns, id.strip_prefix(&format!("{}::", self.ns)).unwrap_or(id));
        self.put(&meta_id, "meta", &json!({"class": class, "parents": [class], "properties": props, "getters": [], "setters": setters}));
    }

    /// The state of `Mic:main` as the peer holds it now.
    pub fn show_mic(&mut self) {
        let id = self.mic_id();
        let state = if self.error.is_some() { "error" } else if self.muted { "muted" } else { "listening" };
        self.put(&id, "state", &json!(state));
        self.put(&id, "muted", &json!(self.muted));
        match self.error.clone() { Some(e) => self.put(&id, "error", &json!(e)), None => self.put(&id, "error", &J::Null) }
        self.put(&id, "utterances", &json!(self.ids));
        self.meta(&id, "Mic", &["state", "muted", "error", "utterances"], json!([{"name": "muted", "prop": "muted"}]));
    }

    /// The device could not be opened, or went away (`None`: it is open).
    pub fn set_error(&mut self, e: Option<String>) { if self.error != e { self.error = e; self.show_mic(); } }

    /// Takes what the seat wrote. The only write accepted is `muted`, a boolean; the verdict goes back to the writer.
    pub fn tick(&mut self) -> Result<(), String> {
        let events = self.owner.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                // nothing here is made by a write (only `muted` is writable, and the mic is always there): there is nothing to take back
                let refused = w.run(self, |_, _| true, Bridge::apply, |_, _| {});
                self.owner.reply(w.wid(), refused)?;
            }
        }
        if let Err(e) = self.owner.drive() { eprintln!("graphlink-voice: {e}"); }
        Ok(())
    }

    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        if id != self.mic_id() { return Some(format!("{id}: only {} can be written (its `muted`); the utterances are the peer's", self.mic_id())); }
        match (prop, value) {
            ("muted", J::Bool(m)) => { self.muted = *m; if *m { self.error = None; } self.show_mic(); None }
            ("muted", _) => Some(format!("refused: {id}.muted is a boolean")),
            _ => Some(format!("{id}.{prop} is not writable: only `muted` is")),
        }
    }

    /// An utterance is shown; the ones past `keep` are retired. Its id is the end in milliseconds, made unique.
    pub fn add_utterance(&mut self, text: &str, at: f64, duration_ms: u64, confidence: f64, level: f64, lang: &str, vec: &[f32]) {
        let n = ((at * 1000.0) as u64).max(self.last_n + 1);
        self.last_n = n;
        let id = format!("{}::Utterance:{n}", self.ns);
        self.put(&id, "text", &json!(text));
        self.put(&id, "at", &json!(at));
        self.put(&id, "duration_ms", &json!(duration_ms));
        self.put(&id, "confidence", &json!(confidence));
        self.put(&id, "level", &json!(level));
        self.put(&id, "lang", &json!(lang));
        self.put(&id, "vec", &json!(vec));
        self.meta(&id, "Utterance", &["text", "at", "duration_ms", "confidence", "level", "lang", "vec"], json!([]));
        self.ids.push_back(id);
        for gone in to_retire(&mut self.ids, self.keep) {
            let meta_id = format!("{}::#meta:{}", self.ns, gone.strip_prefix(&format!("{}::", self.ns)).unwrap_or(&gone));
            for g in [gone, meta_id] { if let Err(e) = self.owner.retire(&g) { eprintln!("graphlink-voice: cannot retire {g}: {e}"); } }
        }
        // the list the seat reads to find them (a seat can read only the ids it knows, the way `os::Processes:running.members` names the processes)
        let mic = self.mic_id();
        self.put(&mic, "utterances", &json!(self.ids));
    }

    pub fn is_closed(&self) -> bool { self.owner.is_closed() }
}
