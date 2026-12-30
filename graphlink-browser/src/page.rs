//! One tab: a thread of its own owns the work that waits on the browser (navigating, clicking, typing); the bridge only reads what it published and says what to do next.
//! The page is followed by an event, not a clock: a script in every document (`page.js`) reports the DOM changing, the load finishing and a field changing through a DevTools binding, and each report reads the page again.
use headless_chrome::protocol::cdp::Page::AddScriptToEvaluateOnNewDocument;
use headless_chrome::protocol::cdp::Runtime::Evaluate;
use headless_chrome::browser::tab::point::Point;
use headless_chrome::{Browser, LaunchOptions, Tab};
use serde_json::{json, Value as J};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAGE_JS: &str = include_str!("page.js");
const READ_JS: &str = include_str!("read.js");
const ACT_JS: &str = include_str!("act.js");
const CHOOSE_JS: &str = include_str!("choose.js");

pub type Props = Vec<(String, J)>;
/// What an act says about itself once it is done (`ok`, `result`); empty while it is in flight.
pub type Outcome = Arc<Mutex<Option<Props>>>;

pub fn outcome(ok: bool, result: &str) -> Props { vec![("ok".into(), json!(ok)), ("result".into(), json!(result))] }

pub enum Cmd { Navigate(String), Refresh, Act { out: Outcome, kind: String, props: J } }

/// The browser of the peer: one process, launched when the first tab is wanted, closed with the peer.
pub struct Host {
    pub chrome: Option<String>,
    /// a Chrome user-data directory (a sign-in made once in it persists); None: a fresh one per run
    pub profile: Option<String>,
    /// show the window (the default is headless)
    pub headed: bool,
    /// variables set in the browser's environment only (the peer's own is not changed), and extra command-line arguments; empty by default
    pub env: Vec<(String, String)>,
    pub args: Vec<String>,
    browser: Mutex<Option<Arc<Browser>>>,
    stopped: AtomicBool,
    /// the tabs open right now
    pub open: AtomicUsize,
}

impl Host {
    pub fn new(chrome: Option<String>) -> Host { Host::with(chrome, None, false) }
    pub fn with(chrome: Option<String>, profile: Option<String>, headed: bool) -> Host { Host { chrome, profile, headed, env: vec![], args: vec![], browser: Mutex::new(None), stopped: AtomicBool::new(false), open: AtomicUsize::new(0) } }

    /// The browser is started with these variables (in its environment only) and arguments besides its own.
    pub fn launched_with(mut self, env: Vec<(String, String)>, args: Vec<String>) -> Host { self.env = env; self.args = args; self }

    /// A tab of the browser, which is launched with the first one. Whoever opens it closes it (`open` counts the tabs open).
    pub fn new_tab(&self) -> Result<Arc<Tab>, String> {
        let mut g = self.browser.lock().unwrap();
        if self.stopped.load(Ordering::SeqCst) { return Err("the peer is stopping".into()); }
        if g.is_none() {
            let path = crate::chrome::find(self.chrome.as_deref())?;
            // no limit of ours: the connection to the browser is not dropped for being idle
            let idle = Duration::from_secs(60 * 60 * 24 * 365 * 10);
            let opts = LaunchOptions::default_builder().path(Some(path.clone().into())).headless(!self.headed).user_data_dir(self.profile.as_ref().map(std::path::PathBuf::from)).idle_browser_timeout(idle).args(self.args.iter().map(|a| std::ffi::OsStr::new(a.as_str())).collect()).process_envs(if self.env.is_empty() { None } else { Some(self.env.iter().cloned().collect()) }).build().map_err(|e| e.to_string())?;
            *g = Some(Arc::new(Browser::new(opts).map_err(|e| format!("cannot start the browser {path}: {e}"))?));
        }
        let tab = g.as_ref().unwrap().new_tab().map_err(|e| format!("cannot open a tab: {e}"))?;
        self.open.fetch_add(1, Ordering::SeqCst);
        Ok(tab)
    }

    /// The peer is stopping: the browser goes (its process with it).
    /// The browser's process is ended here, not left to the last holder of its handle (a tab's thread may still hold one): closed through its protocol, then SIGTERM, then SIGKILL, and reaped. Its helpers go with it.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let Some(b) = self.browser.lock().unwrap().take() else { return };
        let pid = b.get_process_id();
        drop(b);
        let Some(pid) = pid else { return };
        let pid = pid as libc::pid_t;
        for sig in [libc::SIGTERM, libc::SIGKILL] {
            if gone(pid) { return; }
            unsafe { libc::kill(pid, sig); }
            let end = std::time::Instant::now() + Duration::from_secs(3);
            while std::time::Instant::now() < end && !gone(pid) { std::thread::sleep(Duration::from_millis(20)); }
        }
    }
}

impl Drop for Host { fn drop(&mut self) { self.stop(); } }

/// The process is not there (reaped here, or already by its owner).
fn gone(pid: libc::pid_t) -> bool {
    let mut st = 0;
    let r = unsafe { libc::waitpid(pid, &mut st, libc::WNOHANG) };
    r == pid || (r == -1 && unsafe { libc::kill(pid, 0) } == -1)
}

/// What the bridge and the tab's thread share.
pub struct Shared { pub props: Mutex<Props>, pub tab: Mutex<Option<Arc<Tab>>>, pub closed: AtomicBool }

impl Shared {
    pub fn new() -> Shared { Shared { props: Mutex::new(idle()), tab: Mutex::new(None), closed: AtomicBool::new(false) } }
    /// The tab is closed (the page was deleted, or the peer stops): whoever asks first does it.
    pub fn close(&self, host: &Host) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(t) = self.tab.lock().unwrap().take() { let _ = t.close(false); host.open.fetch_sub(1, Ordering::SeqCst); }
    }
}

pub fn idle() -> Props { page_props("idle", "", "", "", json!([]), "") }
pub fn page_props(status: &str, title: &str, final_url: &str, text: &str, elements: J, error: &str) -> Props {
    vec![("status".into(), json!(status)), ("title".into(), json!(title)), ("final_url".into(), json!(final_url)), ("text".into(), json!(text)), ("elements".into(), elements), ("error".into(), json!(error))]
}

/// Evaluate an expression in the tab; it must give text.
pub fn eval(tab: &Tab, expr: &str) -> Result<String, String> {
    let r = tab.call_method(Evaluate {
        expression: expr.to_string(), return_by_value: Some(true), generate_preview: None, silent: Some(true), await_promise: Some(false), include_command_line_api: None, user_gesture: Some(true),
        object_group: None, context_id: None, throw_on_side_effect: None, timeout: None, disable_breaks: None, repl_mode: None, allow_unsafe_eval_blocked_by_csp: None, unique_context_id: None, serialization_options: None,
    }).map_err(|e| e.to_string())?;
    if let Some(d) = r.exception_details { return Err(d.exception.and_then(|e| e.description).unwrap_or(d.text)); }
    r.result.value.and_then(|v| v.as_str().map(String::from)).ok_or_else(|| "the page answered nothing".to_string())
}

fn lit(v: &J) -> String { v.to_string() }

/// The tab's thread: commands in, props out. Ends when the page is closed or the browser is gone.
pub fn work(host: Arc<Host>, sh: Arc<Shared>, rx: Receiver<Cmd>, tx: Sender<Cmd>) {
    let mut tab: Option<Arc<Tab>> = None;
    let mut nav_error: Option<String> = None;
    'life: while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while let Ok(c) = rx.try_recv() { batch.push(c); }
        let n = batch.len();
        for (i, cmd) in batch.into_iter().enumerate() {
            if sh.closed.load(Ordering::SeqCst) { break 'life; }
            match cmd {
                Cmd::Refresh => { if i + 1 < n { continue; } if let Some(t) = &tab { refresh(t, &sh, &nav_error); } }
                Cmd::Navigate(url) => {
                    if tab.is_none() {
                        match open_tab(&host, &sh, &tx) {
                            Ok(t) => tab = Some(t),
                            Err(why) => { *sh.props.lock().unwrap() = page_props("error", "", "", "", json!([]), &why); continue; }
                        }
                    }
                    let t = tab.as_ref().unwrap();
                    nav_error = None;
                    set_status(&sh, "loading");
                    match t.navigate_to(&url) {
                        Ok(_) => refresh(t, &sh, &nav_error),
                        Err(e) => { let why = format!("{url}: {e}"); nav_error = Some(why.clone()); set_error(&sh, &why); }
                    }
                }
                Cmd::Act { out, kind, props } => {
                    let done = match &tab { None => Err("the page has no document yet: write its url first".to_string()), Some(t) => act(t, &kind, &props) };
                    if let (Some(ms), Some(t)) = (props.get("wait_ms").and_then(J::as_u64), &tab) { std::thread::sleep(Duration::from_millis(ms)); refresh(t, &sh, &nav_error); }
                    let mut g = out.lock().unwrap();
                    if g.is_none() { *g = Some(match done { Ok(()) => outcome(true, "ok"), Err(why) => outcome(false, &why) }); }
                    drop(g);
                    if let Some(t) = &tab { refresh(t, &sh, &nav_error); }
                }
            }
        }
    }
}

fn open_tab(host: &Host, sh: &Shared, tx: &Sender<Cmd>) -> Result<Arc<Tab>, String> {
    let tab = host.new_tab()?;
    let setup = (|| -> Result<(), String> {
        tab.enable_runtime().map_err(|e| e.to_string())?;
        let tx = Mutex::new(tx.clone());
        tab.expose_function("glchanged", Arc::new(move |_: J| { let _ = tx.lock().unwrap().send(Cmd::Refresh); })).map_err(|e| e.to_string())?;
        tab.call_method(AddScriptToEvaluateOnNewDocument { source: PAGE_JS.to_string(), world_name: None, include_command_line_api: None, run_immediately: None }).map_err(|e| e.to_string())?;
        Ok(())
    })();
    let mut g = sh.tab.lock().unwrap();
    if let Err(why) = setup { drop(g); let _ = tab.close(false); host.open.fetch_sub(1, Ordering::SeqCst); return Err(format!("cannot set up the tab: {why}")); }
    if sh.closed.load(Ordering::SeqCst) { drop(g); let _ = tab.close(false); host.open.fetch_sub(1, Ordering::SeqCst); return Err("the page was closed".into()); }
    *g = Some(tab.clone());
    Ok(tab)
}

fn set_status(sh: &Shared, status: &str) {
    let mut p = sh.props.lock().unwrap();
    for (k, v) in p.iter_mut() { if k == "status" { *v = json!(status); } else if k == "error" { *v = json!(""); } }
}
fn set_error(sh: &Shared, why: &str) {
    let mut p = sh.props.lock().unwrap();
    for (k, v) in p.iter_mut() { if k == "status" { *v = json!("error"); } else if k == "error" { *v = json!(why); } }
}

/// Read the page again and publish it. A read that fails (the document is being replaced) is left to the next event: the new document reports itself.
fn refresh(tab: &Tab, sh: &Shared, nav_error: &Option<String>) {
    let Ok(s) = eval(tab, READ_JS) else { return };
    let Ok(v) = serde_json::from_str::<J>(&s) else { return };
    let get = |k: &str| v.get(k).and_then(J::as_str).unwrap_or("").to_string();
    if let Some(why) = nav_error { set_error(sh, why); return; }
    let status = if get("ready") == "complete" { "ok" } else { "loading" };
    *sh.props.lock().unwrap() = page_props(status, &get("title"), &get("url"), &get("text"), v.get("elements").cloned().unwrap_or(json!([])), "");
}

fn element(props: &J) -> Result<u64, String> {
    match props.get("element") { Some(J::Number(n)) => n.as_u64(), Some(J::String(s)) => s.parse().ok(), _ => None }.ok_or_else(|| "this act needs `element`: the id of an element of the page".to_string())
}

fn read_answer(s: &str) -> Result<J, String> {
    let v: J = serde_json::from_str(s).map_err(|e| e.to_string())?;
    match v.get("err").and_then(J::as_str) { Some(why) => Err(why.to_string()), None => Ok(v) }
}

fn act(tab: &Tab, kind: &str, props: &J) -> Result<(), String> {
    let call = |k: &str, arg: &J| -> Result<J, String> { read_answer(&eval(tab, &format!("({ACT_JS})({}, {})", lit(&json!(k)), lit(arg)))?) };
    match kind {
        "click" => {
            let id = element(props)?;
            let v = call("click", &json!(id))?;
            let (x, y) = (v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0));
            tab.click_point(Point { x, y }).map_err(|e| format!("the click failed: {e}"))?;
            Ok(())
        }
        "type" => {
            let id = element(props)?;
            let text = props.get("text").and_then(J::as_str).ok_or("a type act needs `text`")?;
            let v = call("focus", &json!(id))?;
            if v.get("select").is_some() { read_answer(&eval(tab, &format!("({CHOOSE_JS})({id}, {})", lit(&json!(text))))?)?; return Ok(()); }
            if text.is_empty() { tab.press_key("Backspace").map_err(|e| e.to_string())?; }
            for c in text.chars() {
                let s = c.to_string();
                if tab.press_key(&s).is_err() { tab.send_character(&s).map_err(|e| format!("cannot type {s:?}: {e}"))?; }
            }
            if props.get("submit") == Some(&json!(true)) { tab.press_key("Enter").map_err(|e| e.to_string())?; }
            Ok(())
        }
        "press" => {
            let key = props.get("key").and_then(J::as_str).ok_or("a press act needs `key` (Enter, Tab, Escape, ArrowDown, a letter...)")?;
            tab.press_key(key).map_err(|e| format!("cannot press {key}: {e}"))?;
            Ok(())
        }
        "scroll" => {
            let to = match props.get("to") {
                Some(J::String(s)) if s == "top" || s == "bottom" => json!(s),
                Some(J::Number(n)) => json!(n.as_u64().unwrap_or(0)),
                Some(J::String(s)) if s.parse::<u64>().is_ok() => json!(s.parse::<u64>().unwrap()),
                _ => return Err("a scroll act needs `to`: top, bottom or the id of an element".into()),
            };
            call("scroll", &to)?;
            Ok(())
        }
        other => Err(format!("unknown act {other}")),
    }
}
