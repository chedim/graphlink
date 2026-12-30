//! The turn of the bridge: a Page the seat creates is a tab; its acts are made on it; what the tab shows is published as props of the same entities; removing an entity forgets it (a Page: the tab is closed).
use crate::page::{self, Cmd, Host, Outcome, Shared};
use crate::peer::Peer;
use graphlink_core::draft::Drafts;
use graphlink_core::batch;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

const ACTS: [&str; 4] = ["click", "type", "press", "scroll"];

struct Tab { sh: Arc<Shared>, tx: Sender<Cmd> }
struct Act { out: Outcome, class: &'static str }
enum Target<'a> { Page(&'a str), Act(&'a str, &'static str) }

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    host: Arc<Host>,
    pages: BTreeMap<String, Tab>,
    /// the acts made (`<key>:<kind>:<n>`): an act is done once
    acts: BTreeMap<String, Act>,
    seen: HashMap<String, Vec<(String, J)>>,
    /// the acts the seat is making prop by prop (its door writes `element`, then `text`, ...): done when a turn passes with no write to them
    drafts: Drafts,
}

impl Drop for Bridge { fn drop(&mut self) { self.shutdown(); } }

impl Bridge {
    /// `chrome`: the browser's path as the owner gave it (`--chrome`); None finds one (CHROME, PATH, the usual places) when the first tab is wanted.
    pub fn new(peer: Peer, ns: &str, chrome: Option<String>) -> Bridge { Bridge::with_host(peer, ns, Host::new(chrome)) }

    /// A bridge over a browser host the owner configured (a profile, window, arguments).
    pub fn with_host(peer: Peer, ns: &str, host: Host) -> Bridge { Bridge { peer, ns: ns.to_string(), host: Arc::new(host), pages: BTreeMap::new(), acts: BTreeMap::new(), seen: HashMap::new(), drafts: Drafts::new() } }

    /// How many tabs are open (tests read it).
    pub fn tabs(&self) -> usize { self.host.open.load(Ordering::SeqCst) }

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
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-browser: {e}"); }
        Ok(())
    }

    fn target<'a>(&self, id: &'a str) -> Option<Target<'a>> {
        let rest = id.strip_prefix(&format!("{}::Page:", self.ns)).filter(|r| !r.is_empty())?;
        for k in ACTS { if let Some((key, n)) = rest.rsplit_once(&format!(":{k}:")) { if !key.is_empty() && !n.is_empty() { return Some(Target::Act(rest, k)); } } }
        Some(Target::Page(rest))
    }
    /// A page or an act of this id is there (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool { match self.target(id) { Some(Target::Page(k)) => self.pages.contains_key(k), Some(Target::Act(r, _)) => self.acts.contains_key(r), None => true } }

    /// A refused batch takes back what it began: a page it opened is closed, an act it began is forgotten.
    fn discard(&mut self, id: &str) { self.apply(id, "", &J::Null); }


    /// One edit of the graph, made true in the browser. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        match self.target(id) {
            None => Some(format!("{id}: only {0}::Page:<key> and its acts ({0}::Page:<key>:click|type|press|scroll:<n>) can be edited", self.ns)),
            Some(Target::Page(key)) => self.page_edit(key, prop, value),
            Some(Target::Act(rest, kind)) => self.act_edit(id, rest, kind, prop, value),
        }
    }

    fn page_edit(&mut self, key: &str, prop: &str, value: &J) -> Option<String> {
        match (prop, value) {
            ("", J::Null) => { if let Some(p) = self.pages.remove(key) { p.sh.close(&self.host); } None }
            ("", v) => {
                let url = v.get("props").and_then(|p| p.get("url"));
                self.ensure(key);
                match url { None | Some(J::Null) => None, Some(J::String(u)) => { self.go(key, u); None } Some(_) => Some("refused: url is text".into()) }
            }
            ("url", J::String(u)) => { self.ensure(key); self.go(key, u); None }
            ("url", _) => Some("refused: url is text".into()),
            _ => Some(format!("{}::Page:{key}.{prop} is not writable: only `url` is (the page is read from it)", self.ns)),
        }
    }

    fn ensure(&mut self, key: &str) {
        if self.pages.contains_key(key) { return; }
        let (tx, rx) = channel();
        let sh = Arc::new(Shared::new());
        let (host, shc, txc) = (self.host.clone(), sh.clone(), tx.clone());
        std::thread::spawn(move || page::work(host, shc, rx, txc));
        self.pages.insert(key.to_string(), Tab { sh, tx });
    }

    fn go(&mut self, key: &str, url: &str) {
        let p = &self.pages[key];
        { let mut props = p.sh.props.lock().unwrap(); for (k, v) in props.iter_mut() { if k == "status" { *v = json!("loading"); } else if k == "error" { *v = json!(""); } } }
        let _ = p.tx.send(Cmd::Navigate(url.to_string()));
    }

    /// An act: created with its props (or by writing them one by one, the seat's door), it is done once and says its outcome on itself; deleting it forgets it.
    fn act_edit(&mut self, id: &str, rest: &str, kind: &'static str, prop: &str, value: &J) -> Option<String> {
        if prop.is_empty() && value.is_null() { self.acts.remove(rest); self.drafts.forget(id); return None; }
        if !prop.is_empty() && !self.acts.contains_key(rest) { self.drafts.write(id, prop, value); return None; }
        if !prop.is_empty() { return Some(format!("{id}.{prop} is not writable: an act is created once, with its props")); }
        if self.acts.contains_key(rest) { return None; }
        self.do_act(rest, kind, value.get("props").cloned().unwrap_or_else(|| json!({})));
        None
    }

    fn do_act(&mut self, rest: &str, kind: &'static str, props: J) {
        let key = rest.rsplit_once(&format!(":{kind}:")).map(|(k, _)| k).unwrap_or(rest);
        let out: Outcome = Arc::new(Mutex::new(None));
        match self.pages.get(key) {
            None => *out.lock().unwrap() = Some(page::outcome(false, &format!("there is no page {key}: create {}::Page:{key} with its url first", self.ns))),
            Some(p) => { let _ = p.tx.send(Cmd::Act { out: out.clone(), kind: kind.to_string(), props }); }
        }
        self.acts.insert(rest.to_string(), Act { out, class: match kind { "click" => "Click", "type" => "Type", "press" => "Press", _ => "Scroll" } });
    }

    /// The acts written prop by prop in an earlier turn and not since are done now, once, with what was written.
    fn make_drafts(&mut self) {
        for (id, props) in self.drafts.ready() {
            let Some(Target::Act(rest, kind)) = self.target(&id) else { continue };
            let rest = rest.to_string();
            self.do_act(&rest, kind, J::Object(props));
        }
    }

    /// The peer is stopping: every tab is closed and the browser with them; an act still in flight is answered with an error; what was published is sent.
    pub fn shutdown(&mut self) {
        for a in self.acts.values() { let mut g = a.out.lock().unwrap(); if g.is_none() { *g = Some(page::outcome(false, "the peer is stopping: the act was not finished")); } }
        for p in self.pages.values() { p.sh.close(&self.host); }
        self.host.stop();
        if self.peer.is_open() { self.sync(); let _ = self.peer.drive(); }
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        let mut nodes: Vec<(String, &str, Vec<(String, J)>)> = vec![];
        for (key, p) in &self.pages { nodes.push((format!("{}::Page:{key}", self.ns), "Page", p.sh.props.lock().unwrap().clone())); }
        for (rest, a) in &self.acts { if let Some(props) = a.out.lock().unwrap().clone() { nodes.push((format!("{}::Page:{rest}", self.ns), a.class, props)); } }
        nodes.push((format!("{}::About:main", self.ns), "About", vec![("doc".into(), json!(ABOUT_DOC)), ("text".into(), json!(about_text(&self.ns)))]));
        for (eid, class, props) in &nodes {
            live.insert(eid.clone());
            let meta_id = meta_id(&self.ns, eid);
            live.insert(meta_id.clone());
            if self.seen.get(eid) != Some(props) {
                for (name, v) in props { if let Err(e) = self.peer.publish(eid, name, v) { eprintln!("graphlink-browser: cannot publish {eid}.{name} yet: {e}"); } }
                let setters = if *class == "Page" { json!([{"name": "url", "prop": "url"}]) } else { json!([]) };
                let meta = json!({"class": class, "parents": [class], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": setters});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-browser: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid.clone(), props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-browser: cannot retire {gone}: {e}"); } }
    }
}

/// `<ns>::#meta:Page:<key>` for `<ns>::Page:<key>`: the names of a node as the seat reads them.
fn meta_id(ns: &str, eid: &str) -> String { format!("{ns}::#meta:{}", eid.strip_prefix(&format!("{ns}::")).unwrap_or(eid)) }

const ABOUT_DOC: &str = "a real browser: open pages in tabs, read them as text and elements, click, type, press keys and scroll";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    r#"This peer drives a real headless Chrome (the host's own; this peer downloads none). Create <ns>::Page:<key> (<key> is your own name for the tab) with url, or write url on it later: the tab opens or goes to that address. Read status (idle before a url, loading, ok, or error), title, final_url (where the tab is now, after redirects and links), text (the page as readable text, a line per block, what a person sees), elements (what a person can act on: a list of {id, role, text, href?, value?}; role is link, button, textbox, checkbox, radio, select...; text is its words or its label; href is a link's absolute address; value is a field's content) and error (why a page could not load, in plain words; also when no browser is installed). An element's id stays the same while the page's current load lasts; a new navigation or reload gives new ids, so read elements again after going somewhere. The page is followed: when it changes by itself (a script, a reload, a click that navigates) text and elements are published again.
Acts: create <ns>::Page:<key>:<act>:<n> with its props (<n> is your own number; a repeated <n> does nothing). Each says its outcome on itself: ok (true or false) and result (ok, or why it was refused: the element is not on the page, is not clickable, is not a text field; nothing was done). Optional on every act: wait_ms, how long to wait after the act before it answers, so that what the page does in reaction is already in text.
- click (<ns>::Page:<key>:click:<n>) with element (an id): clicks it the way a person does.
- type (<ns>::Page:<key>:type:<n>) with element, text and, optionally, submit (true: press Enter after): replaces what the field holds with text; for a select, text is the option to choose.
- press (<ns>::Page:<key>:press:<n>) with key (Enter, Tab, Escape, ArrowDown, a letter...): presses it where the focus is.
- scroll (<ns>::Page:<key>:scroll:<n>) with to: top, bottom, or an element id.
Delete the Page entity to close its tab; delete an act to forget it. There are no screenshots and no scripts to run in a page."#.replace("<ns>", ns)
}
