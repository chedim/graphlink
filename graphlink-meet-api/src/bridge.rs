//! The turn of the bridge: an entity the seat creates (`Space`, `Search`, `Conference`, `Transcript`) is a job made on its own thread; what Google answers is published as props of the same entity; removing the entity forgets it.
use crate::google::{self, Endpoints, Google, Props};
use crate::peer::Peer;
use graphlink_core::batch;
use graphlink_vault::{Native, Store};
use serde_json::{json, Map, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

type Done = Receiver<Result<Props, String>>;

struct Ent {
    class: &'static str,
    rx: Done,
    started: f64,
    t0: Instant,
    /// what the job answered, once it has
    end: Option<Props>,
    /// a Space's `end` act in flight
    ending: Option<Done>,
}

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    google: Arc<Google>,
    ents: BTreeMap<String, Ent>,
    seen: HashMap<String, Props>,
    /// entities the seat is making prop by prop: id -> (props so far, written in this turn); made when a turn passes with no write to it
    drafts: BTreeMap<String, (Map<String, J>, bool)>,
}

const CLASSES: [&str; 4] = ["Space", "Search", "Conference", "Transcript"];

fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

impl Bridge {
    /// the peer on the machine's own secret store and Google's endpoints (or the environment's)
    pub fn new(peer: Peer, ns: &str) -> Bridge { Bridge::with(peer, ns, Arc::new(Native), Endpoints::from_env()) }
    /// the peer on a given store and endpoints (a test's `Memory` and fake server)
    pub fn with(peer: Peer, ns: &str, store: Arc<dyn Store>, ep: Endpoints) -> Bridge {
        Bridge { peer, ns: ns.to_string(), google: Arc::new(Google::new(ep, store)), ents: BTreeMap::new(), seen: HashMap::new(), drafts: BTreeMap::new() }
    }

    pub fn tick(&mut self, _now: f64) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, Bridge::made, Bridge::apply, Bridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        self.make_drafts();
        if self.peer.is_open() { self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-meet-api: {e}"); }
        Ok(())
    }

    fn made(&self, id: &str) -> bool { self.ents.contains_key(id) }

    /// A refused batch takes back the entity it began: its draft, and what it asked of the world is not asked.
    fn discard(&mut self, id: &str) { self.ents.remove(id); self.drafts.remove(id); }

    /// `(class, key)` of `<ns>::<Class>:<key>`
    fn split(&self, id: &str) -> Option<(&'static str, String)> {
        let rest = id.strip_prefix(&format!("{}::", self.ns))?;
        let (c, key) = rest.split_once(':')?;
        CLASSES.iter().find(|k| **k == c).filter(|_| !key.is_empty()).map(|c| (*c, key.to_string()))
    }

    /// One edit of the graph, made true in the world. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let Some((class, key)) = self.split(id) else { return Some(format!("{id}: only {0}::Space:<key>, {0}::Search:<key>, {0}::Conference:<id> and {0}::Transcript:<id> can be edited", self.ns)) };
        match (prop, value) {
            ("", J::Null) => { self.ents.remove(id); self.drafts.remove(id); None }
            ("", v) => {
                if self.ents.contains_key(id) { return Some(format!("refused: {id} exists (it is made once; use a new name)")); }
                let props = v.get("props").cloned().unwrap_or_else(|| json!({}));
                let Some(props) = props.as_object() else { return Some("refused: props must be an object".into()) };
                if let Err(why) = check(class, props) { return Some(why); }
                self.make(id, class, &key, props);
                None
            }
            ("end", J::Bool(true)) if class == "Space" && self.ents.contains_key(id) => self.end(id),
            (p, v) if !self.ents.contains_key(id) => { let d = self.drafts.entry(id.to_string()).or_insert_with(|| (Map::new(), false)); d.0.insert(p.to_string(), v.clone()); d.1 = true; None }
            _ => Some(format!("{id}.{prop} is not writable: the entity is its creation, the answer is read from it{}", if class == "Space" { " (the act is end = true)" } else { "" })),
        }
    }

    fn end(&mut self, id: &str) -> Option<String> {
        let e = self.ents.get_mut(id)?;
        if e.ending.is_some() { return Some("refused: the conference is being ended".into()); }
        let Some(name) = e.end.as_ref().and_then(|p| p.iter().find(|(k, _)| k == "name")).and_then(|(_, v)| v.as_str()).map(String::from) else { return Some("refused: the space is not made (it has no name)".into()) };
        let g = self.google.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || { let _ = tx.send(google::end_conference(&g, &name).map(|_| vec![])); });
        e.ending = Some(rx);
        None
    }

    fn make(&mut self, id: &str, class: &'static str, key: &str, props: &Map<String, J>) {
        let g = self.google.clone();
        let (tx, rx) = channel();
        let (key, access, space) = (key.to_string(), props.get("access").and_then(J::as_str).map(String::from), props.get("space").and_then(J::as_str).unwrap_or("").to_string());
        std::thread::spawn(move || {
            let r = match class {
                "Space" => google::create_space(&g, access.as_deref()),
                "Search" => google::search(&g, &space),
                "Conference" => google::conference(&g, &key),
                _ => google::transcript(&g, &key),
            };
            let _ = tx.send(r);
        });
        self.ents.insert(id.to_string(), Ent { class, rx, started: now(), t0: Instant::now(), end: None, ending: None });
    }

    /// The entities written prop by prop in an earlier turn and not since are made now, once, with what was written (a refusal cannot be said any more: it is the entity's `error`).
    fn make_drafts(&mut self) {
        let ready: Vec<String> = self.drafts.iter().filter(|(_, d)| !d.1).map(|(k, _)| k.clone()).collect();
        for d in self.drafts.values_mut() { d.1 = false; }
        for id in ready {
            let Some((props, _)) = self.drafts.remove(&id) else { continue };
            let Some((class, _)) = self.split(&id) else { continue };
            if let Err(why) = check(class, &props) {
                let (_, rx) = channel();
                let why = why.strip_prefix("refused: ").unwrap_or(&why).to_string();
                self.ents.insert(id, Ent { class, rx, started: now(), t0: Instant::now(), end: Some(vec![("status".into(), json!("error")), ("error".into(), json!(why)), ("ms".into(), json!(0))]), ending: None });
            } else if let Some((_, key)) = self.split(&id) { self.make(&id, class, &key, &props); }
        }
    }

    /// The peer is stopping: a job still in flight is answered with an error, and what it published is sent.
    pub fn shutdown(&mut self) {
        for e in self.ents.values_mut().filter(|e| e.end.is_none()) {
            e.end = Some(vec![("status".into(), json!("error")), ("error".into(), json!("the peer is stopping: the request was not finished")), ("ms".into(), json!(e.t0.elapsed().as_millis() as u64))]);
        }
        if self.peer.is_open() { self.sync(); let _ = self.peer.drive(); }
    }

    fn publish_all(&mut self, id: &str, class: &str, props: &Props, live: &mut HashSet<String>, seen: &mut HashMap<String, Props>) {
        let meta_id = meta_id(&self.ns, id);
        live.insert(id.to_string());
        live.insert(meta_id.clone());
        if self.seen.get(id) != Some(props) {
            for (name, v) in props { if let Err(e) = self.peer.publish(id, name, v) { eprintln!("graphlink-meet-api: cannot publish {id}.{name} yet: {e}"); } }
            let meta = json!({"class": class, "parents": [class], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": []});
            if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-meet-api: cannot publish {meta_id} yet: {e}"); }
        }
        seen.insert(id.to_string(), props.clone());
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Props> = HashMap::new();
        let mut out: Vec<(String, &'static str, Props)> = vec![];
        for (id, e) in self.ents.iter_mut() {
            while let Ok(r) = e.rx.try_recv() {
                if e.end.is_some() { continue; }
                let mut p = match r {
                    Ok(mut p) => { p.insert(0, ("status".into(), json!("ok"))); p }
                    Err(why) => vec![("status".into(), json!("error")), ("error".into(), json!(why))],
                };
                p.push(("ms".into(), json!(e.t0.elapsed().as_millis() as u64)));
                e.end = Some(p);
            }
            if let Some(rx) = &e.ending {
                if let Ok(r) = rx.try_recv() {
                    e.ending = None;
                    if let Some(end) = e.end.as_mut() {
                        end.retain(|(k, _)| k != "ended" && k != "error");
                        match r { Ok(_) => end.push(("ended".into(), json!(true))), Err(why) => { end.push(("ended".into(), json!(false))); end.push(("error".into(), json!(why))); } }
                    }
                }
            }
            let mut props: Props = vec![("started".into(), json!(e.started)), ("finished".into(), json!(e.end.is_some()))];
            if let Some(end) = &e.end { props.extend(end.iter().cloned()); }
            out.push((id.clone(), e.class, props));
        }
        for (id, class, props) in out { self.publish_all(&id, class, &props, &mut live, &mut seen); }
        // the peer says what it is: one entity, its doc and its help text
        let eid = format!("{}::About:main", self.ns);
        let about: Props = vec![("doc".into(), json!(ABOUT_DOC)), ("text".into(), json!(about_text(&self.ns)))];
        if self.seen.get(&eid) != Some(&about) {
            for (k, v) in &about { if let Err(e) = self.peer.publish(&eid, k, v) { eprintln!("graphlink-meet-api: cannot publish {eid}.{k} yet: {e}"); } }
            let meta = json!({"class": "About", "parents": ["About"], "properties": ["doc", "text"], "getters": [], "setters": []});
            let mid = meta_id(&self.ns, &eid);
            if let Err(e) = self.peer.publish(&mid, "meta", &meta) { eprintln!("graphlink-meet-api: cannot publish {mid} yet: {e}"); }
        }
        live.insert(eid.clone()); live.insert(meta_id(&self.ns, &eid));
        seen.insert(eid, about);
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-meet-api: cannot retire {gone}: {e}"); } }
    }
}

/// What the seat wrote on an entity, checked: the refusal says which prop is wrong. A Transcript or Conference id is checked where the call is made (its error is the entity's).
fn check(class: &str, props: &Map<String, J>) -> Result<(), String> {
    let known: &[&str] = match class { "Space" => &["access"], "Search" => &["space"], _ => &[] };
    if let Some(p) = props.keys().find(|k| !known.contains(&k.as_str())) { return Err(format!("refused: {p} is not a prop of a {class}{}", if known.is_empty() { String::new() } else { format!(" (its props: {})", known.join(", ")) })); }
    match (class, props.get("access"), props.get("space")) {
        ("Space", Some(a), _) if !a.as_str().is_some_and(|a| !a.is_empty()) => Err("refused: access is OPEN, TRUSTED or RESTRICTED".into()),
        ("Search", _, s) if !s.and_then(J::as_str).is_some_and(|s| !s.is_empty()) => Err("refused: space is needed: a resource name (spaces/<id>), a meeting code or a meeting url".into()),
        _ => Ok(()),
    }
}

/// `<ns>::#meta:Space:<key>` for `<ns>::Space:<key>`: the names of a node as the seat reads them.
fn meta_id(ns: &str, eid: &str) -> String { format!("{ns}::#meta:{}", eid.strip_prefix(&format!("{ns}::")).unwrap_or(eid)) }

const ABOUT_DOC: &str = "Google Meet: create a meeting space, end its conference, read what a finished meeting left (participants, transcripts, recordings)";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    "This peer is the Google Meet REST API. Every entity is made once (a new name for each) and deleting it forgets it. Read finished on it, then status (ok or error) and error (why, in plain words). Create <ns>::Space:<key> to make a meeting space (optional access: OPEN, TRUSTED or RESTRICTED); it shows name, meeting_uri (the link to share), meeting_code and access. Write end = true on a made Space to end its active conference; ended says whether it did. Create <ns>::Search:<key> with space (a spaces/<id> name, a meeting code or a meeting url) to list its conferences: the ids. Create <ns>::Conference:<id> to read one: start, end (not while it runs), space, participants ({name, start, end}), transcripts ({id, state, docs_uri}) and recordings ({id, state, drive_uri}). Create <ns>::Transcript:<id> with a transcript's id from a Conference (conference/transcript) to read entries: {participant, text, start}. Google's credentials are the vault secrets google-client-id, google-client-secret and google-refresh-token, written once as vault::Secret:<name>; without one an entity is an error that names it. A transcript exists only when the meeting was transcribed, and its file some time after the meeting ends (state FILE_GENERATED).".replace("<ns>", ns)
}
