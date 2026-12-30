//! The turn of the bridge: a Meeting the seat creates is a tab in the meeting; its acts are made on it; what the tab shows is published as props of the same entities; removing an entity forgets it (a Meeting: the tab is closed, which leaves the meeting).
use crate::session::{self, Cmd, Shared};
use crate::{Config, Peer};
use graphlink_browser::page::{outcome, Host, Outcome};
use graphlink_core::batch;
use serde_json::{json, Map, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

const ACTS: [&str; 4] = ["say", "leave", "unmute", "mute"];

struct Meeting { sh: Arc<Shared>, tx: Sender<Cmd> }
struct Act { out: Outcome, class: &'static str }
enum Target<'a> { Meeting(&'a str), Act(&'a str, &'static str) }

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    cfg: Config,
    host: Arc<Host>,
    meetings: BTreeMap<String, Meeting>,
    /// the acts made (`<key>:<kind>:<n>`): an act is done once
    acts: BTreeMap<String, Act>,
    seen: HashMap<String, Vec<(String, J)>>,
    /// entities the seat is making prop by prop (its door writes `url`, then `name`...): id -> (props so far, written in this turn); made when a turn passes with no write to it
    drafts: BTreeMap<String, (Map<String, J>, bool)>,
}

impl Drop for Bridge { fn drop(&mut self) { self.shutdown(); } }

impl Bridge {
    pub fn new(peer: Peer, ns: &str, cfg: Config) -> Bridge {
        let host = Arc::new(Host::with(cfg.chrome.clone(), cfg.profile.clone(), cfg.headed).launched_with(cfg.browser_launch().0, cfg.browser_launch().1));
        Bridge { peer, ns: ns.to_string(), cfg, host, meetings: BTreeMap::new(), acts: BTreeMap::new(), seen: HashMap::new(), drafts: BTreeMap::new() }
    }

    /// How many tabs are open (tests read it).
    pub fn tabs(&self) -> usize { self.host.open.load(std::sync::atomic::Ordering::SeqCst) }

    pub fn tick(&mut self, _now: f64) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, Bridge::made, Bridge::apply, Bridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        self.make_drafts();
        for m in self.meetings.values() { let _ = m.tx.send(Cmd::Look); }
        if self.peer.is_open() { self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-meet: {e}"); }
        Ok(())
    }

    fn target<'a>(&self, id: &'a str) -> Option<Target<'a>> {
        let rest = id.strip_prefix(&format!("{}::Meeting:", self.ns)).filter(|r| !r.is_empty())?;
    /// A meeting or an act of this id is there (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool { match self.target(id) { Some(Target::Meeting(k)) => self.meetings.contains_key(k), Some(Target::Act(r, _)) => self.acts.contains_key(r), None => true } }

    /// A refused batch takes back what it began: a meeting it joined is left, an act it began is forgotten.
    fn discard(&mut self, id: &str) { self.apply(id, "", &J::Null); }

        for k in ACTS { if let Some((key, n)) = rest.rsplit_once(&format!(":{k}:")) { if !key.is_empty() && !n.is_empty() { return Some(Target::Act(rest, k)); } } }
        Some(Target::Meeting(rest))
    }

    /// One edit of the graph, made true in the browser. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        match self.target(id) {
            None => Some(format!("{id}: only {0}::Meeting:<key> and its acts ({0}::Meeting:<key>:say|leave|unmute|mute:<n>) can be edited", self.ns)),
            Some(Target::Meeting(key)) => { let key = key.to_string(); self.meeting_edit(id, &key, prop, value) }
            Some(Target::Act(rest, kind)) => { let rest = rest.to_string(); self.act_edit(id, &rest, kind, prop, value) }
        }
    }

    fn meeting_edit(&mut self, id: &str, key: &str, prop: &str, value: &J) -> Option<String> {
        match (prop, value) {
            ("", J::Null) => { self.drafts.remove(id); if let Some(m) = self.meetings.remove(key) { m.sh.close(&self.host); } None }
            ("", v) => self.make_meeting(key, v.get("props").and_then(J::as_object).cloned().unwrap_or_default()).err().map(|why| format!("refused: {why}")),
            (p, v) if !self.meetings.contains_key(key) => self.draft(id, p, v),
            _ => Some(format!("{id}.{prop} is not writable: a meeting is joined once, by its url and name (use a new key for another)")),
        }
    }

    /// Join: the url is checked, a thread opens the tab.
    fn make_meeting(&mut self, key: &str, props: Map<String, J>) -> Result<(), String> {
        if self.meetings.contains_key(key) { return Err(format!("{}::Meeting:{key} exists (a meeting is joined once; use a new key)", self.ns)); }
        let create = match props.get("create") { None | Some(J::Null) => false, Some(J::Bool(b)) => *b, Some(_) => return Err("`create` is true or false".into()) };
        let given = props.get("url").filter(|u| !u.is_null());
        if create && given.is_some() { return Err("`create` and `url` together: a Meeting joins the meeting at `url` or makes a new one (`create`), not both".into()); }
        let url = if create {
            match &self.cfg.also_allow { Some(o) => format!("{o}/new"), None => "https://meet.google.com/new".to_string() }
        } else {
            let url = given.and_then(J::as_str).ok_or("a Meeting needs `url`: https://meet.google.com/xxx-xxxx-xxx (or `create`: true for a new meeting)")?.to_string();
            meeting_url(&url, self.cfg.also_allow.as_deref())?;
            url
        };
        if create && self.cfg.profile.is_none() {
            self.meeting_over(key, "a meeting can be made only by a signed-in profile: this peer has none (the owner starts it with --profile <dir>, signed in to Google); nothing was opened. Join an existing meeting with its url instead");
            return Ok(());
        }
        let name = match props.get("name") { None | Some(J::Null) => String::new(), Some(J::String(s)) => s.clone(), Some(_) => return Err("`name` is text".into()) };
        let (tx, rx) = channel();
        let sh = Arc::new(Shared::new());
        let (host, shc, keep, also) = (self.host.clone(), sh.clone(), self.cfg.keep, self.cfg.also_allow.clone());
        std::thread::spawn(move || session::work(host, shc, rx, url, name, keep, create, also));
        self.meetings.insert(key.to_string(), Meeting { sh, tx });
        Ok(())
    }

    /// An act: created with its props, it is done once and says its outcome on itself; deleting it forgets it.
    fn act_edit(&mut self, id: &str, rest: &str, kind: &'static str, prop: &str, value: &J) -> Option<String> {
        if prop.is_empty() && value.is_null() { self.acts.remove(rest); self.drafts.remove(id); return None; }
        if prop.is_empty() { self.make_act(rest, kind, value.get("props").and_then(J::as_object).cloned().unwrap_or_default()); return None; }
        if self.acts.contains_key(rest) { return Some(format!("{id}.{prop} is not writable: an act is created once, with its props")); }
        self.draft(id, prop, value)
    }

    fn make_act(&mut self, rest: &str, kind: &'static str, props: Map<String, J>) {
        if self.acts.contains_key(rest) { return; }
        let key = rest.rsplit_once(&format!(":{kind}:")).map(|(k, _)| k).unwrap_or(rest);
        let out: Outcome = Arc::new(Mutex::new(None));
        let refuse = |why: String| *out.lock().unwrap() = Some(outcome(false, &why));
        match (self.meetings.get(key), kind, props.get("text")) {
            (None, ..) => refuse(format!("there is no meeting {key}: create {}::Meeting:{key} with its url first", self.ns)),
            (Some(_), "unmute" | "mute", _) if self.cfg.mic_source.is_none() => refuse("no microphone is configured for this peer: the owner starts it with --mic-source <source>; nothing was touched".into()),
            (Some(m), "unmute" | "mute", _) => { let _ = m.tx.send(Cmd::Mic { out: out.clone(), on: kind == "unmute" }); }
            (Some(_), "say", None) => refuse("a say act needs `text`".into()),
            (Some(_), "say", Some(t)) if t.as_str().is_none() => refuse("`text` is text".into()),
            (Some(m), "say", Some(t)) => { let _ = m.tx.send(Cmd::Say { out: out.clone(), text: t.as_str().unwrap_or("").to_string() }); }
            (Some(m), _, _) => { let _ = m.tx.send(Cmd::Leave { out: out.clone() }); }
        }
        self.acts.insert(rest.to_string(), Act { out, class: match kind { "say" => "Say", "unmute" => "Unmute", "mute" => "Mute", _ => "Leave" } });
    }

    /// One prop of an entity being made prop by prop.
    fn draft(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let d = self.drafts.entry(id.to_string()).or_insert_with(|| (Map::new(), false));
        d.0.insert(prop.to_string(), value.clone());
        d.1 = true;
        None
    }

    /// The entities written prop by prop in an earlier turn and not since are made now, once. One that cannot be made exists, `status` `error`, with the reason: a refusal cannot be said any more.
    fn make_drafts(&mut self) {
        let ready: Vec<String> = self.drafts.iter().filter(|(_, d)| !d.1).map(|(k, _)| k.clone()).collect();
        for d in self.drafts.values_mut() { d.1 = false; }
        for id in ready {
            let Some((props, _)) = self.drafts.remove(&id) else { continue };
            match self.target(&id) {
                Some(Target::Act(rest, kind)) => { let (rest, kind) = (rest.to_string(), kind); self.make_act(&rest, kind, props); }
                Some(Target::Meeting(key)) => {
                    let key = key.to_string();
                    if let Err(why) = self.make_meeting(&key, props) { self.meeting_over(&key, &why); }
                }
                None => {}
            }
        }
    }

    /// A Meeting the peer cannot join: it exists, over, with the reason.
    fn meeting_over(&mut self, key: &str, why: &str) {
        let (tx, _rx) = channel();
        let sh = Arc::new(Shared::new());
        *sh.props.lock().unwrap() = session::meeting_props("error", why, &[], &[], &[], None);
        self.meetings.insert(key.to_string(), Meeting { sh, tx });
    }

    /// The peer is stopping: an act still in flight is answered with an error; every tab is closed and the browser with them; what was published is sent.
    pub fn shutdown(&mut self) {
        for a in self.acts.values() { let mut g = a.out.lock().unwrap(); if g.is_none() { *g = Some(outcome(false, "the peer is stopping: the act was not finished")); } }
        for m in self.meetings.values() { m.sh.close(&self.host); }
        self.host.stop();
        if self.peer.is_open() { self.sync(); let _ = self.peer.drive(); }
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        let mut nodes: Vec<(String, &str, Vec<(String, J)>)> = vec![];
        for (key, m) in &self.meetings { nodes.push((format!("{}::Meeting:{key}", self.ns), "Meeting", m.sh.props.lock().unwrap().clone())); }
        for (rest, a) in &self.acts { if let Some(props) = a.out.lock().unwrap().clone() { nodes.push((format!("{}::Meeting:{rest}", self.ns), a.class, props)); } }
        nodes.push((format!("{}::About:main", self.ns), "About", vec![("doc".into(), json!(ABOUT_DOC)), ("text".into(), json!(about_text(&self.ns)))]));
        for (eid, class, props) in &nodes {
            live.insert(eid.clone());
            let meta_id = format!("{}::#meta:{}", self.ns, eid.strip_prefix(&format!("{}::", self.ns)).unwrap_or(eid));
            live.insert(meta_id.clone());
            if self.seen.get(eid) != Some(props) {
                for (name, v) in props { if let Err(e) = self.peer.publish(eid, name, v) { eprintln!("graphlink-meet: cannot publish {eid}.{name} yet: {e}"); } }
                let setters = if *class == "Meeting" { json!([{"name": "url", "prop": "url"}, {"name": "create", "prop": "create"}, {"name": "name", "prop": "name"}]) } else { json!([]) };
                let meta = json!({"class": class, "parents": [class], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": setters});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-meet: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid.clone(), props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-meet: cannot retire {gone}: {e}"); } }
    }
}

/// A Meet link: `https://meet.google.com/xxx-xxxx-xxx` (a query after it is allowed), or the one extra origin the owner of the library allowed.
pub fn meeting_url(url: &str, also: Option<&str>) -> Result<(), String> {
    let bad = || format!("{url:?} is not a Meet link: https://meet.google.com/xxx-xxxx-xxx");
    let rest = ["https://meet.google.com/"].into_iter().chain(also).find_map(|o| url.strip_prefix(o).map(|r| r.trim_start_matches('/'))).ok_or_else(bad)?;
    let code = rest.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = code.split('-').collect();
    let ok = parts.len() == 3 && [3, 4, 3].iter().zip(&parts).all(|(n, p)| p.len() == *n && p.bytes().all(|b| b.is_ascii_lowercase()));
    if ok { Ok(()) } else { Err(bad()) }
}

const ABOUT_DOC: &str = "join a Google Meet meeting as a participant: read it as live captions, write in its chat";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    r#"This peer joins a Google Meet meeting in the host's Chrome (its own sign-in if the owner gave it a profile, else as a guest). Create <ns>::Meeting:<key> (<key> is your own name for the meeting) with url (https://meet.google.com/xxx-xxxx-xxx) and, to join as a guest, name (the display name people see). To start a new meeting instead, write create = true and no url (only when the owner gave this peer a signed-in profile): it makes the meeting, joins it, and publishes its url and code on the Meeting, so you can pass the link on; create and url together are refused. It joins with the microphone and the camera off; the camera is never turned on. Read muted (true or false: the page's own microphone state, once it shows). The microphone can be turned on only when the owner gave this peer a microphone (--mic-source). Read status (joining, waiting while the host has not let you in (it waits as long as it takes), joined, ended, or error), error (why, in plain words: a sign-in wall, the host declined, no browser), participants (names), captions (a list of {speaker, text, at}: what people said, from Meet's live captions, newest last; a line that is still being spoken grows) and messages (the chat: {from, text, at}, newest last). A meeting is joined once: for another meeting, or to join again, use a new key.
Acts: create <ns>::Meeting:<key>:<act>:<n> (<n> is your own number; a repeated <n> does nothing). Each says its outcome on itself: ok (true or false) and result (ok, or why it was refused: not in the meeting yet, the chat is not on the page; nothing was done).
- say (<ns>::Meeting:<key>:say:<n>) with text: posts it in the meeting chat.
- leave (<ns>::Meeting:<key>:leave:<n>): leaves the meeting; status becomes ended.
- unmute and mute (<ns>::Meeting:<key>:unmute:<n>, :mute:<n>): turn the microphone on or off in the call; refused in words when not joined or when this peer has no microphone configured; muted follows what the page shows.
Delete the Meeting entity to close its tab (which also leaves the meeting); delete an act to forget it. This peer cannot speak aloud."#.replace("<ns>", ns)
}

#[cfg(test)]
mod tests {
    use super::meeting_url;

    #[test]
    fn only_meet_links_are_joined() {
        assert!(meeting_url("https://meet.google.com/abc-defg-hij", None).is_ok());
        assert!(meeting_url("https://meet.google.com/abc-defg-hij?authuser=1", None).is_ok());
        for bad in ["https://meet.google.com/", "https://meet.google.com/abcdefghij", "http://meet.google.com/abc-defg-hij", "https://evil.example/abc-defg-hij", "https://meet.google.com/abc-defg-hij/x", "https://meet.google.com.evil.example/abc-defg-hij", "https://meet.google.com/ABC-defg-hij"] {
            assert!(meeting_url(bad, None).is_err(), "{bad}");
        }
        assert!(meeting_url("http://127.0.0.1:9/abc-defg-hij", Some("http://127.0.0.1:9")).is_ok());
    }
}
