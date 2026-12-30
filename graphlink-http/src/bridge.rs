//! The turn of the bridge: a Fetch entity the seat creates is a request made; its response is published as props of the same entity; removing the entity forgets it.
use crate::client;
use crate::peer::Peer;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

enum Msg { Chunk(String), Done(Result<client::Response, String>) }

struct Fetch { rx: Receiver<Msg>, started: f64, t0: Instant, chunks: Vec<String>, stream: bool, end: Option<Vec<(String, J)>> }

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    fetches: BTreeMap<String, Fetch>,
    seen: HashMap<String, Vec<(String, J)>>,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str) -> Bridge { Bridge { peer, ns: ns.to_string(), fetches: BTreeMap::new(), seen: HashMap::new() } }

    pub fn tick(&mut self, _now: f64) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Event::Op(Op::Wr { wid, id, prop, value }) = e {
                let refused = self.apply(id, prop, value);
                self.peer.reply(wid, refused)?;
            }
        }
        if self.peer.is_open() { self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-http: {e}"); }
        Ok(())
    }

    /// One edit of the graph, made true in the world. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        if !id.strip_prefix(&format!("{}::Fetch:", self.ns)).is_some_and(|k| !k.is_empty()) { return Some(format!("{id}: only {}::Fetch:<name> can be edited", self.ns)); }
        match (prop, value) {
            // removed from the graph: the request is forgotten (one in flight is dropped)
            ("", J::Null) => { self.fetches.remove(id); None }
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
            _ => Some(format!("{id}.{prop} is not writable: the request is the entity's creation, the response is read from it")),
        }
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

const ABOUT_DOC: &str = "web requests: create a Fetch, read its response";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    "This peer makes web requests. Create <ns>::Fetch:<name> with url to make the request. Optional: method (default GET), headers, body, timeout_s, stream, bearer_env, as. With as text the body is the web page as readable text (no tags, scripts or styles; paragraphs, headings, list items and table rows stay on their own lines); with as markdown it is the page as markdown (headings, lists, links, code; inline link targets as the page wrote them); with as raw, the default, it is the response exactly as it came. A body that is not HTML (JSON, plain text) is left as it is in every mode. With as text or markdown on an HTML page, links is a list of {text, url} for the page's links, urls made absolute. A request is made once: a new name for each. Read finished on the entity, then status (ok or error), http_status, head, headers, body, links, final_url and ms; error says why a request failed. With stream, the pieces so far are chunks. Redirects are not followed: a 3xx is the response, its location header says where to go (make a new request there), and final_url is the url that answered, which is the url asked. Delete the entity to forget the request.".replace("<ns>", ns)
}
