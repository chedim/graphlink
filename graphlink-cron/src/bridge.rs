//! The turn of the bridge: the seat's edits of the graph arm, disarm and remove timers, the timers due at `now` fire, and what changed is published.
use crate::peer::Peer;
use graphlink_core::batch;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};

/// One timer: the epoch second it was armed for (it stays shown after the firing), whether it is still armed, and, once it has fired, the turn's clock.
#[derive(Default)]
struct Timer { at: Option<f64>, armed: bool, fired: Option<f64> }

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    /// the Cron entities of the graph, by name
    timers: BTreeMap<String, Timer>,
    seen: HashMap<String, Vec<(String, J)>>,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str) -> Bridge { Bridge { peer, ns: ns.to_string(), timers: BTreeMap::new(), seen: HashMap::new() } }

    /// One turn at the clock `now` (epoch seconds): the writes the seat forwarded, then the timers that are due, then the publication.
    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, Bridge::made, Bridge::apply, Bridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        for t in self.timers.values_mut() {
            if let (true, Some(at)) = (t.armed, t.at) { if at <= now { t.armed = false; t.fired = Some(now); } }   // once: the timer is spent
        }
        if self.peer.is_open() { self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-cron: {e}"); }
        Ok(())
    }

    /// A timer of this name is there (a refused batch takes back only the ones it began).
    fn made(&self, id: &str) -> bool { self.name_of(id).is_ok_and(|n| self.timers.contains_key(&n)) }

    /// A refused batch takes back the timer it began.
    fn discard(&mut self, id: &str) { if let Ok(n) = self.name_of(id) { self.timers.remove(&n); } }

    fn name_of(&self, id: &str) -> Result<String, String> {
        id.strip_prefix(&format!("{}::Cron:", self.ns)).filter(|r| !r.is_empty()).map(String::from).ok_or_else(|| format!("{id}: only {}::Cron:<name> can be edited", self.ns))
    }

    /// One edit of the graph. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let name = match self.name_of(id) { Ok(n) => n, Err(why) => return Some(why) };
        match (prop, value) {
            // the entity is removed from the graph: the timer is disarmed with it
            ("", J::Null) => { self.timers.remove(&name); None }
            // the entity is created: it is a description, armed only if it brings `at`
            ("", v) => match v.get("props").and_then(|p| p.get("at")) {
                None | Some(J::Null) => { self.timers.entry(name).or_default(); None }
                Some(a) => match a.as_f64() { Some(at) => { self.timers.insert(name, Timer { at: Some(at), armed: true, fired: None }); None } None => Some(format!("refused: {id}.at is an epoch second (a number) or null")) },
            },
            // a write of `at` replaces the schedule and clears the last receipt; null disarms
            ("at", J::Null) => { let t = self.timers.entry(name).or_default(); t.at = None; t.armed = false; t.fired = None; None }
            ("at", a) => match a.as_f64() { Some(at) => { self.timers.insert(name, Timer { at: Some(at), armed: true, fired: None }); None } None => Some(format!("refused: {id}.at is an epoch second (a number) or null")) },
            _ => Some(format!("{id}.{prop} is not writable: only `at` is, and removing the entity disarms the timer")),
        }
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        for (name, t) in &self.timers {
            let mut props: Vec<(String, J)> = vec![("at".into(), t.at.map(|a| json!(a)).unwrap_or(J::Null)), ("armed".into(), json!(t.armed))];
            // the receipt is null until it fires (a cell cannot be taken away, only changed)
            props.push(("status".into(), t.fired.map(|_| json!("ok")).unwrap_or(J::Null)));
            props.push(("rc".into(), t.fired.map(|_| json!(0)).unwrap_or(J::Null)));
            props.push(("fired".into(), t.fired.map(|f| json!(f)).unwrap_or(J::Null)));
            let eid = format!("{}::Cron:{name}", self.ns);
            let meta_id = meta_id(&self.ns, &eid);
            live.insert(eid.clone());
            live.insert(meta_id.clone());
            if self.seen.get(&eid) != Some(&props) {
                for (k, v) in &props { if let Err(e) = self.peer.publish(&eid, k, v) { eprintln!("graphlink-cron: cannot publish {eid}.{k} yet: {e}"); } }
                let meta = json!({"class": "Cron", "parents": ["Cron"], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": [{"name": "at", "prop": "at"}]});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-cron: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid, props);
        }
        // the peer says what it is: one entity, its doc and its help text
        {
            let eid = format!("{}::About:main", self.ns);
            let meta_id = meta_id(&self.ns, &eid);
            let props: Vec<(String, J)> = vec![("doc".into(), json!(ABOUT_DOC)), ("text".into(), json!(about_text(&self.ns)))];
            live.insert(eid.clone());
            live.insert(meta_id.clone());
            if self.seen.get(&eid) != Some(&props) {
                for (k, v) in &props { if let Err(e) = self.peer.publish(&eid, k, v) { eprintln!("graphlink-cron: cannot publish {eid}.{k} yet: {e}"); } }
                let meta = json!({"class": "About", "parents": ["About"], "properties": ["doc", "text"], "getters": [], "setters": []});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-cron: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid, props);
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-cron: cannot retire {gone}: {e}"); } }
    }
}

/// `<ns>::#meta:Cron:<name>` for `<ns>::Cron:<name>`: the names of a node as the seat reads them.
fn meta_id(ns: &str, eid: &str) -> String { format!("{ns}::#meta:{}", eid.strip_prefix(&format!("{ns}::")).unwrap_or(eid)) }

const ABOUT_DOC: &str = "one-shot timers: an entity fires once at an epoch second";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    "This peer is a clock of one-shot timers. A timer is <ns>::Cron:<name>. Create it with at (an epoch second) to arm it, or without at to describe it; write at to arm it again (null disarms); delete it to disarm. Read armed on the entity and, once it has fired, status (ok), rc (0) and fired (the epoch second it fired). A timer fires once.".replace("<ns>", ns)
}
