//! The turn of the bridge: a Fetch entity the seat creates is a request made (a Query, a web search); its response is published as props of the same entity; removing the entity forgets it.
use graphlink_vault::{Native, Store};
use std::sync::Arc;
use crate::{client, search};
use crate::peer::Peer;
use graphlink_core::batch;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

enum Msg { Chunk(String), Done(Result<client::Response, String>) }

struct Fetch { rx: Receiver<Msg>, started: f64, t0: Instant, chunks: Vec<String>, stream: bool, end: Option<Vec<(String, J)>> }

struct Query { rx: Receiver<Result<Vec<J>, String>>, started: f64, t0: Instant, end: Option<Vec<(String, J)>> }

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    fetches: BTreeMap<String, Fetch>,
    queries: BTreeMap<String, Query>,
    seen: HashMap<String, Vec<(String, J)>>,
    /// entities the seat is making prop by prop (its door writes `url`, then `as`, ...): id -> (props so far, written in this turn); made when a turn passes with no write to it
    drafts: BTreeMap<String, (serde_json::Map<String, J>, bool)>,
    /// where the search key (the secret `tavily`) is read from, by name, when a request is built
    store: Arc<dyn Store>,
}

impl Bridge {
    /// the peer on the machine's own secret store
    pub fn new(peer: Peer, ns: &str) -> Bridge { Bridge::with_store(peer, ns, Arc::new(Native)) }
    /// the peer on a given store (a test's `Memory`)
    pub fn with_store(peer: Peer, ns: &str, store: Arc<dyn Store>) -> Bridge { Bridge { peer, ns: ns.to_string(), fetches: BTreeMap::new(), queries: BTreeMap::new(), seen: HashMap::new(), drafts: BTreeMap::new(), store } }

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
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-http: {e}"); }
        Ok(())
    }

    /// A request or a search of this id is there (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool { self.fetches.contains_key(id) || self.queries.contains_key(id) }

    /// A refused batch takes back the request it began: dropped, with what was written to it.
    fn discard(&mut self, id: &str) { self.fetches.remove(id); self.queries.remove(id); self.drafts.remove(id); }

    /// One edit of the graph, made true in the world. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        if id.strip_prefix(&format!("{}::Query:", self.ns)).is_some_and(|k| !k.is_empty()) { return self.apply_query(id, prop, value); }
        if !id.strip_prefix(&format!("{}::Fetch:", self.ns)).is_some_and(|k| !k.is_empty()) { return Some(format!("{id}: only {0}::Fetch:<name> and {0}::Query:<name> can be edited", self.ns)); }
        match (prop, value) {
            // removed from the graph: the request is forgotten (one in flight is dropped)
            ("", J::Null) => { self.fetches.remove(id); self.drafts.remove(id); None }
            // created: the request is made
            ("", v) => {
                if self.fetches.contains_key(id) { return Some(format!("refused: {id} exists (a request is made once; use a new name)")); }
                let req = v.get("props").cloned().unwrap_or_else(|| json!({}));
                if !req.is_object() { return Some("refused: props must be an object".into()); }
                let stream = req.get("stream").and_then(J::as_bool).unwrap_or(false);
                let (tx, rx) = channel();
                let txc = tx.clone();
                std::thread::spawn(move || {
                    let r = client::request(&req, &mut |t| { let _ = txc.send(Msg::Chunk(t.to_string())); });
                    let _ = tx.send(Msg::Done(r));
                });
                let started = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                self.fetches.insert(id.to_string(), Fetch { rx, started, t0: Instant::now(), chunks: vec![], stream, end: None });
                None
            }
            // written prop by prop (the seat's door makes an entity so): kept, the request is made when the writes are over
            (p, v) if !self.fetches.contains_key(id) => self.draft(id, p, v),
            _ => Some(format!("{id}.{prop} is not writable: the request is the entity's creation, the response is read from it")),
        }
    }

    /// One prop of an entity being made prop by prop.
    fn draft(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let d = self.drafts.entry(id.to_string()).or_insert_with(|| (serde_json::Map::new(), false));
        d.0.insert(prop.to_string(), value.clone());
        d.1 = true;
        None
    }

    /// The entities written prop by prop in an earlier turn and not since are made now, once, with what was written (a missing `url` or `text` is the entity's `error`, as a refusal cannot be said any more).
    fn make_drafts(&mut self) {
        let ready: Vec<String> = self.drafts.iter().filter(|(_, d)| !d.1).map(|(k, _)| k.clone()).collect();
        for d in self.drafts.values_mut() { d.1 = false; }
        for id in ready {
            let Some((props, _)) = self.drafts.remove(&id) else { continue };
            let v = json!({"props": props});
            let r = if id.strip_prefix(&format!("{}::Query:", self.ns)).is_some() { self.apply_query(&id, "", &v) } else { self.apply(&id, "", &v) };
            if let Some(why) = r { self.refused_made(&id, why); }
        }
    }

    /// A made entity the peer cannot run: it exists, over, with the reason.
    fn refused_made(&mut self, id: &str, why: String) {
        let started = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let why = why.strip_prefix("refused: ").unwrap_or(&why).to_string();
        if id.contains("::Query:") {
            let (_, rx) = channel();
            self.queries.insert(id.to_string(), Query { rx, started, t0: Instant::now(), end: Some(vec![("status".into(), json!("error")), ("error".into(), json!(why)), ("ms".into(), json!(0))]) });
        } else {
            let (_, rx) = channel();
            self.fetches.insert(id.to_string(), Fetch { rx, started, t0: Instant::now(), chunks: vec![], stream: false, end: Some(vec![("status".into(), json!("error")), ("head".into(), json!(why)), ("error".into(), json!(why)), ("ms".into(), json!(0))]) });
        }
    }

    /// A Query: created, the search is made on a thread; removed, it is forgotten.
    fn apply_query(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        match (prop, value) {
            ("", J::Null) => { self.queries.remove(id); self.drafts.remove(id); None }
            ("", v) => {
                if self.queries.contains_key(id) { return Some(format!("refused: {id} exists (a search is made once; use a new name)")); }
                let props = v.get("props").cloned().unwrap_or_else(|| json!({}));
                if let Err(why) = search::check(&props) { return Some(why); }
                let (tx, rx) = channel();
                let store = self.store.clone();
                std::thread::spawn(move || { let _ = tx.send(search::search(&props, store.as_ref())); });
                let started = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                self.queries.insert(id.to_string(), Query { rx, started, t0: Instant::now(), end: None });
                None
            }
            (p, v) if !self.queries.contains_key(id) => self.draft(id, p, v),
            _ => Some(format!("{id}.{prop} is not writable: the question is the entity's creation, the answer is read from it")),
        }
    }

    /// The peer is stopping: a search still in flight is answered with an error, and what it published is sent.
    pub fn shutdown(&mut self) {
        for q in self.queries.values_mut().filter(|q| q.end.is_none()) {
            q.end = Some(vec![("status".into(), json!("error")), ("error".into(), json!("the peer is stopping: the search was not finished")), ("ms".into(), json!(q.t0.elapsed().as_millis() as u64))]);
        }
        if self.peer.is_open() { self.sync(); let _ = self.peer.drive(); }
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        for (eid, f) in self.fetches.iter_mut() {
            while let Ok(m) = f.rx.try_recv() {
                match m {
                    Msg::Chunk(t) => f.chunks.push(t),
                    Msg::Done(r) => {
                        let ms = f.t0.elapsed().as_millis() as u64;
                        let mut p: Vec<(String, J)> = vec![];
                        match r {
                            Ok(r) => {
                                p.push(("status".into(), json!("ok")));
                                p.push(("http_status".into(), json!(r.http_status)));
                                p.push(("head".into(), json!(r.head)));
                                p.push(("headers".into(), J::Object(r.headers)));
                                p.push(("final_url".into(), json!(r.final_url)));
                                if let Some(l) = r.links { p.push(("links".into(), J::Array(l))); }
                                if let Some(b) = r.body { p.push(("body".into(), json!(b))); }
                            }
                            Err(why) => { p.push(("status".into(), json!("error"))); p.push(("head".into(), json!(why))); p.push(("error".into(), json!(why))); }
                        }
                        p.push(("ms".into(), json!(ms)));
                        f.end = Some(p);
                    }
                }
            }
            let mut props: Vec<(String, J)> = vec![("started".into(), json!(f.started)), ("finished".into(), json!(f.end.is_some()))];
            if f.stream { props.push(("chunks".into(), json!(f.chunks))); }
            if let Some(end) = &f.end { props.extend(end.iter().cloned()); }
            live.insert(eid.clone());
            let meta_id = meta_id(&self.ns, eid);
            live.insert(meta_id.clone());
            if self.seen.get(eid) != Some(&props) {
                for (name, v) in &props { if let Err(e) = self.peer.publish(eid, name, v) { eprintln!("graphlink-http: cannot publish {eid}.{name} yet: {e}"); } }
                let meta = json!({"class": "Fetch", "parents": ["Fetch"], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": []});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-http: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid.clone(), props);
        }
        for (eid, q) in self.queries.iter_mut() {
            while let Ok(r) = q.rx.try_recv() {
                if q.end.is_some() { continue; }
                let mut p: Vec<(String, J)> = match r {
                    Ok(results) => vec![("status".into(), json!("ok")), ("results".into(), J::Array(results))],
                    Err(why) => vec![("status".into(), json!("error")), ("error".into(), json!(why))],
                };
                p.push(("ms".into(), json!(q.t0.elapsed().as_millis() as u64)));
                q.end = Some(p);
            }
            let mut props: Vec<(String, J)> = vec![("started".into(), json!(q.started)), ("finished".into(), json!(q.end.is_some()))];
            if let Some(end) = &q.end { props.extend(end.iter().cloned()); }
            live.insert(eid.clone());
            let meta_id = meta_id(&self.ns, eid);
            live.insert(meta_id.clone());
            if self.seen.get(eid) != Some(&props) {
                for (name, v) in &props { if let Err(e) = self.peer.publish(eid, name, v) { eprintln!("graphlink-http: cannot publish {eid}.{name} yet: {e}"); } }
                let meta = json!({"class": "Query", "parents": ["Query"], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": []});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-http: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid.clone(), props);
        }
        // the peer says what it is: one entity, its doc and its help text
        {
            let eid = format!("{}::About:main", self.ns);
            let meta_id = meta_id(&self.ns, &eid);
            let props: Vec<(String, J)> = vec![("doc".into(), json!(ABOUT_DOC)), ("text".into(), json!(about_text(&self.ns)))];
            live.insert(eid.clone());
            live.insert(meta_id.clone());
            if self.seen.get(&eid) != Some(&props) {
                for (k, v) in &props { if let Err(e) = self.peer.publish(&eid, k, v) { eprintln!("graphlink-http: cannot publish {eid}.{k} yet: {e}"); } }
                let meta = json!({"class": "About", "parents": ["About"], "properties": ["doc", "text"], "getters": [], "setters": []});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-http: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid, props);
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-http: cannot retire {gone}: {e}"); } }
    }
}

/// `<ns>::#meta:Fetch:<name>` for `<ns>::Fetch:<name>`: the names of a node as the seat reads them.
fn meta_id(ns: &str, eid: &str) -> String { format!("{ns}::#meta:{}", eid.strip_prefix(&format!("{ns}::")).unwrap_or(eid)) }

const ABOUT_DOC: &str = "web requests and web search: create a Fetch or a Query, read its response";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    "This peer makes web requests. Create <ns>::Fetch:<name> with url to make the request. Optional: method (default GET), headers, body, timeout_s, stream, bearer_env, as. With as text the body is the web page as readable text (no tags, scripts or styles; paragraphs, headings, list items and table rows stay on their own lines); with as markdown it is the page as markdown (headings, lists, links, code; inline link targets as the page wrote them); with as raw, the default, it is the response exactly as it came. A body that is not HTML (JSON, plain text) is left as it is in every mode. With as text or markdown on an HTML page, links is a list of {text, url} for the page's links, urls made absolute. A request is made once: a new name for each. Read finished on the entity, then status (ok or error), http_status, head, headers, body, links, final_url and ms; error says why a request failed. With stream, the pieces so far are chunks. Redirects are not followed: a 3xx is the response, its location header says where to go (make a new request there), and final_url is the url that answered, which is the url asked. Delete the entity to forget the request. To search the web create <ns>::Query:<name> with text, the question. Optional: site (a domain, or a list of domains: only results from them), recent (whole days: only results from the last n days), count (how many results). What is not written is not sent. The key of the search service is the secret named tavily in the vault: write it once as vault::Secret:tavily (create it with a value); it is on no entity, and without it a Query is an error that says so. GRAPHLINK_SEARCH_URL in the peer's environment names another endpoint. A Query is made once, like a Fetch: a new name for each, and deleting it forgets it. Read finished on the entity, then status (ok or error), results (a list of {title, url, snippet}, best first) and error (why it failed, in plain words: the secret tavily is not written, the service refused, no network). A result is a page to read: its url is for a Fetch with as text.".replace("<ns>", ns)
}
