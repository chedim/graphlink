//! One meeting: a thread of its own owns the tab (the browser is graphlink-browser's `Host`). Each `Look` reads the page (`dom.js`), publishes what it shows and does at most one step toward being in the meeting with captions and chat on.
use crate::lines::{self, Line};
use graphlink_browser::page::{eval, outcome, Host, Outcome, Props};
use headless_chrome::browser::tab::point::Point;
use headless_chrome::Tab;
use serde_json::{json, Value as J};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const DOM_JS: &str = include_str!("dom.js");

pub enum Cmd { Look, Say { out: Outcome, text: String }, Mic { out: Outcome, on: bool }, Leave { out: Outcome } }

/// What the bridge and the meeting's thread share.
pub struct Shared { pub props: Mutex<Props>, tab: Mutex<Option<Arc<Tab>>>, closed: AtomicBool }

impl Shared {
    pub fn new() -> Shared { Shared { props: Mutex::new(meeting_props("joining", "", &[], &[], &[], None)), tab: Mutex::new(None), closed: AtomicBool::new(false) } }
    /// The meeting is forgotten (deleted, or the peer stops): the tab closes, which leaves the meeting.
    pub fn close(&self, host: &Host) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(t) = self.tab.lock().unwrap().take() { let _ = t.close(false); host.open.fetch_sub(1, Ordering::SeqCst); }
    }
}

pub fn meeting_props(status: &str, error: &str, participants: &[String], captions: &[Line], messages: &[Line], keep: Option<usize>) -> Props {
    let cut = |v: &[Line]| { let mut v = v.to_vec(); lines::trim(&mut v, keep); v };
    vec![("status".into(), json!(status)), ("error".into(), json!(error)), ("participants".into(), json!(participants)),
         ("captions".into(), lines::to_json(&cut(captions), "speaker")), ("messages".into(), lines::to_json(&cut(messages), "from"))]
}

fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

struct Meeting { muted: Option<bool>, tab: Arc<Tab>, created: bool, also: Option<String>, link: Option<(String, String)>, name: String, keep: Option<usize>, status: String, error: String, people: Vec<String>, captions: Vec<Line>, messages: Vec<Line> }

impl Meeting {
    fn final_state(&self) -> bool { self.status == "ended" || self.status == "error" }
    fn fail(&mut self, why: &str) { self.status = "error".into(); self.error = why.into(); }
    fn publish(&self, sh: &Shared) {
        let mut p = meeting_props(&self.status, &self.error, &self.people, &self.captions, &self.messages, self.keep);
        if let Some((url, code)) = &self.link { p.push(("url".into(), json!(url))); p.push(("code".into(), json!(code))); }
        if let Some(m) = self.muted { p.push(("muted".into(), json!(m))); }
        *sh.props.lock().unwrap() = p;
    }

    fn dom(&self, op: &str, arg: &J) -> Result<J, String> {
        let s = eval(&self.tab, &format!("({DOM_JS})({}, {})", json!(op), arg))?;
        let v: J = serde_json::from_str(&s).map_err(|e| e.to_string())?;
        match v.get("err").and_then(J::as_str) { Some(why) => Err(why.to_string()), None => Ok(v) }
    }

    /// Read the page, publish it, and (when `step`) make the one next step.
    fn look(&mut self, sh: &Shared, step: bool) {
        if self.final_state() { return; }
        // a read that fails (the document is being replaced) is left to the next turn
        let Ok(v) = self.dom("observe", &json!({"name": self.name})) else { return };
        match v["state"].as_str().unwrap_or("loading") {
            "joined" => self.status = "joined".into(),
            "waiting" => self.status = "waiting".into(),
            "ended" => self.status = "ended".into(),
            "declined" => self.fail("the host declined the request to join"),
            "signin" => self.fail("Meet shows a sign-in wall: this peer never signs in. Give it a Chrome profile the operator has signed in with (--profile), or write a name to join as a guest"),
            _ => self.status = "joining".into(),
        }
        if v["needName"] == json!(true) { self.fail("Meet asks for a name to join as: write `name` on the Meeting"); }
        if self.created && self.link.is_none() {
            // /new redirected to the new meeting's address: the page's location, without a query
            let href = v["href"].as_str().unwrap_or("").split(['?', '#']).next().unwrap_or("").to_string();
            if crate::bridge::meeting_url(&href, self.also.as_deref()).is_ok() {
                let code = href.rsplit('/').next().unwrap_or("").to_string();
                self.link = Some((href, code));
            }
        }
        self.muted = v["muted"].as_bool();
        let pairs = |k: &str| -> Vec<(String, String)> { v[k].as_array().map(|a| a.iter().map(|p| (p[0].as_str().unwrap_or("").to_string(), p[1].as_str().unwrap_or("").to_string())).collect()).unwrap_or_default() };
        self.people = v["participants"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let t = now();
        lines::merge_captions(&mut self.captions, &pairs("captions"), t);
        lines::merge_messages(&mut self.messages, &pairs("messages"), t);
        lines::trim(&mut self.captions, self.keep);
        lines::trim(&mut self.messages, self.keep);
        self.publish(sh);
        if step && !self.final_state() { if let Some(n) = v.get("next").filter(|n| !n.is_null()) { let _ = self.step(n); } }
    }

    fn step(&self, next: &J) -> Result<(), String> {
        match next["kind"].as_str() {
            Some("click") => self.click(next["x"].as_f64().unwrap_or(0.0), next["y"].as_f64().unwrap_or(0.0)),
            Some("type") => { self.type_into(next["field"].as_str().unwrap_or("name"), next["text"].as_str().unwrap_or("")) }
            _ => Ok(()),
        }
    }
    fn click(&self, x: f64, y: f64) -> Result<(), String> { self.tab.click_point(Point { x, y }).map(|_| ()).map_err(|e| format!("the click failed: {e}")) }
    fn type_into(&self, field: &str, text: &str) -> Result<(), String> {
        self.dom("focus", &json!(field))?;
        for c in text.chars() { self.tab.send_character(&c.to_string()).map_err(|e| format!("cannot type {c:?}: {e}"))?; }
        Ok(())
    }

    fn say(&mut self, sh: &Shared, text: &str) -> Result<(), String> {
        self.look(sh, false);
        if self.status != "joined" { return Err(format!("not in the meeting (status {}): nothing was posted", self.status)); }
        self.type_into("chat", text)?;
        self.tab.press_key("Enter").map_err(|e| format!("cannot send the message: {e}"))?;
        Ok(())
    }

    /// Click the call's microphone button when the page is not as asked; what the page shows afterwards is published.
    fn mic(&mut self, sh: &Shared, on: bool) -> Result<(), String> {
        self.look(sh, false);
        if self.status != "joined" { return Err(format!("not in the meeting (status {}): the microphone was not touched", self.status)); }
        let at = self.dom("mic", &json!(on))?;
        if at["already"] != json!(true) { self.click(at["x"].as_f64().unwrap_or(0.0), at["y"].as_f64().unwrap_or(0.0))?; }
        self.look(sh, false);
        Ok(())
    }

    fn leave(&mut self, sh: &Shared) -> Result<(), String> {
        self.look(sh, false);
        let at = self.dom("leave", &json!(null))?;
        self.click(at["x"].as_f64().unwrap_or(0.0), at["y"].as_f64().unwrap_or(0.0))?;
        self.status = "ended".into();
        self.publish(sh);
        Ok(())
    }
}

fn answer(out: &Outcome, done: Result<(), String>) {
    let mut g = out.lock().unwrap();
    if g.is_none() { *g = Some(match done { Ok(()) => outcome(true, "ok"), Err(why) => outcome(false, &why) }); }
}

/// The thread of a meeting: open a tab on its url, then turn on the commands. Ends when the meeting is forgotten (the sender is gone) or closed.
pub fn work(host: Arc<Host>, sh: Arc<Shared>, rx: Receiver<Cmd>, url: String, name: String, keep: Option<usize>, created: bool, also: Option<String>) {
    let fail = |why: String| { *sh.props.lock().unwrap() = meeting_props("error", &why, &[], &[], &[], keep); };
    let tab = match host.new_tab() { Ok(t) => t, Err(why) => return fail(why) };
    {
        let mut g = sh.tab.lock().unwrap();
        if sh.closed.load(Ordering::SeqCst) { drop(g); let _ = tab.close(false); host.open.fetch_sub(1, Ordering::SeqCst); return; }
        *g = Some(tab.clone());
    }
    let mut m = Meeting { muted: None, tab: tab.clone(), created, also, link: None, name, keep, status: "joining".into(), error: String::new(), people: vec![], captions: vec![], messages: vec![] };
    if let Err(e) = tab.navigate_to(&url) { m.fail(&format!("{url}: {e}")); m.publish(&sh); }
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while let Ok(c) = rx.try_recv() { batch.push(c); }
        let mut looked = false;
        for cmd in batch {
            if sh.closed.load(Ordering::SeqCst) { return; }
            match cmd {
                Cmd::Look => { if !looked { looked = true; m.look(&sh, true); } }
                Cmd::Say { out, text } => { let r = m.say(&sh, &text); answer(&out, r); }
                Cmd::Mic { out, on } => { let r = m.mic(&sh, on); answer(&out, r); }
                Cmd::Leave { out } => { let r = m.leave(&sh); answer(&out, r); }
            }
        }
    }
}
