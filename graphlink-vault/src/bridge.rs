//! The turn of the bridge: a Secret entity the seat creates, edits (`value`) or deletes is routed to the vault; what it shows is `set` and `set_at`, never the value.
use crate::{check_name, check_value, Vault};
use crate::peer::Peer;
use graphlink_core::batch;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    /// the machine's store, or why there is none
    vault: Result<Vault, String>,
    /// Secrets that exist and answer with an error (no store, or the store refused): name -> the reason in words
    failed: BTreeMap<String, String>,
    seen: HashMap<String, Vec<(String, J)>>,
    /// Secrets the seat is making prop by prop (its door writes `value` with no create): name -> (value so far, written in this turn); made when a turn passes with no write to it
    drafts: BTreeMap<String, (Option<String>, bool)>,
    /// something changed since the props were read (reading the store each turn would ask it each turn)
    dirty: bool,
}

fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

impl Bridge {
    pub fn new(peer: Peer, ns: &str, vault: Result<Vault, String>) -> Bridge {
        Bridge { peer, ns: ns.to_string(), vault, failed: BTreeMap::new(), seen: HashMap::new(), drafts: BTreeMap::new(), dirty: true }
    }

    pub fn tick(&mut self) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, Bridge::made, Bridge::apply, Bridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        self.make_drafts();
        if self.peer.is_open() { self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-vault: {e}"); }
        Ok(())
    }

    fn exists(&self, name: &str) -> bool { self.failed.contains_key(name) || self.vault.as_ref().is_ok_and(|v| v.names().iter().any(|n| n == name)) }

    /// A Secret of this id is there (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool { id.strip_prefix(&format!("{}::Secret:", self.ns)).is_none_or(|n| self.exists(n)) }

    /// A refused batch takes back the Secret it began: its value is forgotten, from the store too.
    fn discard(&mut self, id: &str) { self.apply(id, "", &J::Null); }

    /// One edit of the graph, made true in the store. `None` accepted; `Some(why)` is the refusal (it never repeats a value).
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let Some(name) = id.strip_prefix(&format!("{}::Secret:", self.ns)).filter(|k| !k.is_empty()) else { return Some(format!("{id}: only {}::Secret:<name> can be edited", self.ns)) };
        self.dirty = true;
        match (prop, value) {
            // removed from the graph: the value is forgotten
            ("", J::Null) => { self.drafts.remove(name); self.failed.remove(name); if let Ok(v) = &mut self.vault { v.forget(name); } None }
            // created, with `value` or without
            ("", v) => {
                if self.exists(name) { return Some(format!("refused: {id} exists (write its value, or delete it)")); }
                let props = v.get("props").cloned().unwrap_or_else(|| json!({}));
                let Some(props) = props.as_object() else { return Some("refused: props must be an object".into()) };
                if let Some(other) = props.keys().find(|k| *k != "value") { return Some(format!("refused: a Secret takes only value (not {other})")); }
                let text = match props.get("value") { None => None, Some(J::String(s)) => Some(s.as_str()), Some(_) => return Some("refused: a secret's value is text".into()) };
                if let Err(why) = check_name(name) { return Some(why); }
                if let Some(t) = text { if let Err(why) = check_value(t) { return Some(why); } }
                self.make(name, text);
                None
            }
            ("value", J::String(s)) => {
                if let Err(why) = check_value(s) { return Some(why); }
                if !self.exists(name) {
                    if let Err(why) = check_name(name) { return Some(why); }
                    // written before any create (the seat's door writes prop by prop): kept, the Secret is made when the writes are over
                    let d = self.drafts.entry(name.to_string()).or_insert((None, false));
                    d.0 = Some(s.clone());
                    d.1 = true;
                    return None;
                }
                match &mut self.vault {
                    Ok(v) if !self.failed.contains_key(name) => v.write(name, s, now()).err(),
                    Ok(_) => self.failed.get(name).cloned(),
                    Err(why) => Some(why.clone()),
                }
            }
            ("value", _) => Some("refused: a secret's value is text".into()),
            (p, _) => Some(format!("{id}.{p} is not writable: only value is; delete the entity to forget it")),
        }
    }

    /// Makes the Secret, with its value if one was given; a store that cannot is the Secret's `error`.
    fn make(&mut self, name: &str, value: Option<&str>) {
        match &mut self.vault {
            Ok(v) => { if let Err(why) = v.create(name, value, now()) { v.forget(name); self.failed.insert(name.to_string(), why); } }
            Err(why) => { self.failed.insert(name.to_string(), why.clone()); }
        }
    }

    /// The Secrets whose value was written in an earlier turn and not since are made now, once.
    fn make_drafts(&mut self) {
        let ready: Vec<String> = self.drafts.iter().filter(|(_, d)| !d.1).map(|(k, _)| k.clone()).collect();
        for d in self.drafts.values_mut() { d.1 = false; }
        for name in ready {
            let Some((value, _)) = self.drafts.remove(&name) else { continue };
            self.dirty = true;
            self.make(&name, value.as_deref());
        }
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        let mut names: Vec<String> = self.failed.keys().cloned().collect();
        if let Ok(v) = &self.vault { names.extend(v.names()); }
        for name in names {
            let eid = format!("{}::Secret:{name}", self.ns);
            let props: Vec<(String, J)> = match (self.failed.get(&name), self.seen.get(&eid)) {
                (Some(why), _) => vec![("status".into(), json!("error")), ("error".into(), json!(why))],
                (None, Some(old)) if !self.dirty => old.clone(),
                _ => self.vault.as_ref().ok().and_then(|v| v.props(&name)).unwrap_or_default(),
            };
            self.publish(&eid, "Secret", &props, &["value"], &mut live, &self.seen.get(&eid).cloned());
            seen.insert(eid, props);
        }
        let eid = format!("{}::About:main", self.ns);
        let props: Vec<(String, J)> = vec![("doc".into(), json!(ABOUT_DOC)), ("text".into(), json!(about_text(&self.ns)))];
        self.publish(&eid, "About", &props, &[], &mut live, &self.seen.get(&eid).cloned());
        seen.insert(eid, props);
        self.seen = seen;
        self.dirty = false;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-vault: cannot retire {gone}: {e}"); } }
    }

    fn publish(&mut self, eid: &str, class: &str, props: &[(String, J)], setters: &[&str], live: &mut HashSet<String>, before: &Option<Vec<(String, J)>>) {
        let meta_id = meta_id(&self.ns, eid);
        live.insert(eid.to_string());
        live.insert(meta_id.clone());
        if before.as_deref() == Some(props) { return; }
        for (k, v) in props { if let Err(e) = self.peer.publish(eid, k, v) { eprintln!("graphlink-vault: cannot publish {eid}.{k} yet: {e}"); } }
        let meta = json!({"class": class, "parents": [class], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": setters.iter().map(|s| json!({"name": s, "prop": s})).collect::<Vec<_>>()});
        if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-vault: cannot publish {meta_id} yet: {e}"); }
    }
}

/// `<ns>::#meta:Secret:<name>` for `<ns>::Secret:<name>`: the names of a node as the seat reads them.
fn meta_id(ns: &str, eid: &str) -> String { format!("{ns}::#meta:{}", eid.strip_prefix(&format!("{ns}::")).unwrap_or(eid)) }

const ABOUT_DOC: &str = "secrets kept in the machine's secret store: write a value, never read it back";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    "This peer keeps secrets (API keys, tokens) in the machine's own secret store. A secret is <ns>::Secret:<name>; the name is 1 to 128 characters of letters, digits, - _ and . . Create it, optionally with value, or write its value later; delete the entity to forget the secret from the store. value is write-only: it is one line, not empty, and nothing on the graph ever shows it again. Read set (a value is held) and set_at (the epoch second it was written). Peers that need the secret find it by its name in the store, not through the graph: <ns>::Secret:work-key and jira::Secret:work-key are one secret. If the machine has no secret store, each Secret shows status error and error says why, and nothing is kept.".replace("<ns>", ns)
}
