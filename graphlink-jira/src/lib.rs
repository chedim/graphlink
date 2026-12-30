//! The Jira peer of the graph (see docs/jira.md).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use graphlink_core::batch;
use graphlink_core::draft::Drafts;
use graphlink_shm::peer::Peer;
use graphlink_shm::v2::V2Params;
use graphlink_vault::Vault;
use serde_json::{json, Map, Value as J};

/// The numbers the peer runs with. None of them has a default.
#[derive(Clone, Debug)]
pub struct Opts {
    pub poll_ms: u64,
    pub max_watch: usize,
    pub max_results: usize,
    pub nap_ms: u64,
    /// Bounds every request to Jira.
    pub timeout_ms: u64,
}

/// What the command line may add to a served peer.
#[derive(Default)]
pub struct Extras {
    pub token: Option<String>,
    pub die_with_parent: bool,
}

/// The longest text taken from a writer or from Jira and shown again, in characters.
const SHOWN: usize = 500;
/// The longest jql taken, in bytes.
const JQL_MAX: usize = 4000;
const HIDDEN: &str = "***";
const NEEDS_KEY_FROM: &str = "key_from must be written before the key is sent to this site";
const NO_SITE: &str = "no site";
const NO_ISSUE: &str = "no such issue";
const NO_THREAD: &str = "cannot start a request";
/// The readings of an Issue that come from Jira.
const ISSUE_DATA: [&str; 12] = [
    "summary",
    "description",
    "status",
    "type",
    "priority",
    "assignee",
    "reporter",
    "labels",
    "comments",
    "created",
    "updated",
    "url",
];
/// The readings of a Search that come from Jira.
const SEARCH_DATA: [&str; 2] = ["keys", "more"];
const DOC: &str = "graphlink-jira: the issues of a Jira site as entities";
const TEXT: &str = "Create jira::Secret:<name> with {value: <API key>} (write-only). \
Then create jira::Site:<name> with {site: <https base URL>, email, key_from: <id of the Secret>}. \
The Site shows user, state (checking, ok, error) and error. There is one Site per peer. \
Writing site clears key_from: write key_from again to send the key to the new address. \
Writing key_from rechecks. \
Create jira::Issue:<KEY> (like PROJECT-123), with no props, to watch an issue. \
Create jira::Search:<name> with {jql} to list the keys a query finds; jql can be rewritten. \
Both are fetched at once and then polled; ready is true once Jira answered, error says why not. \
Write an Issue's summary, description (text) or labels (list of texts); the receipt comes when Jira has answered. \
To comment, create jira::Comment:<KEY>:<n> with {body} (n is digits; the Issue must be watched); to change status, create jira::Transition:<KEY>:<n> with {to: <status name>}. \
The peer does it and shows delivered, result (ok, or why not) and, for a Comment, id on that entity. \
Delete any entity by removing it: an Issue, Search, Comment or Transition ends here and deletes nothing in Jira.";

/// Attaches to the graph as `name` and serves the `ns` entities until the seat stops.
pub fn serve(
    name: &str,
    ns: &str,
    v2: V2Params,
    opts: Opts,
    vault: Vault,
) -> Result<(), String> {
    serve_with(name, ns, v2, opts, vault, Extras::default())
}

/// `serve`, with a token, a parent to follow and the v2 transport.
pub fn serve_with(
    name: &str,
    ns: &str,
    v2: V2Params,
    opts: Opts,
    vault: Vault,
    extras: Extras,
) -> Result<(), String> {
    let parent = if extras.die_with_parent {
        std::env::var("GRAPHLINK_PARENT")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or_else(std::os::unix::process::parent_id)
    } else {
        0
    };
    let mut peer = Peer::attach(name, ns, concat!("graphlink-jira ", env!("CARGO_PKG_VERSION")), v2)
        .map_err(|e| format!("cannot attach the seat's rings: {e}"))?;
    if let Some(token) = extras.token {
        peer = peer.with_token(token);
    }
    let (send, results) = channel();
    let (send_found, found) = channel();
    let (send_wrote, wrote) = channel();
    let (send_acted, acted) = channel();
    let mut state = State {
        ns: ns.to_string(),
        timeout: Duration::from_millis(opts.timeout_ms),
        poll: Duration::from_millis(opts.poll_ms),
        max_watch: opts.max_watch,
        max_results: opts.max_results,
        vault,
        secrets: BTreeSet::new(),
        site: None,
        checks: 0,
        send,
        results,
        watches: BTreeMap::new(),
        asked: 0,
        send_found,
        found,
        writing: BTreeMap::new(),
        now_wid: String::new(),
        send_wrote,
        wrote,
        acts: BTreeMap::new(),
        send_acted,
        acted,
        drafts: Drafts::new(),
    };
    loop {
        let events = peer.poll()?;
        let mut receipts = Vec::new();
        for event in &events {
            if let Some(w) = batch::writes(event) {
                state.now_wid = w.wid().to_string();
                let refused = w.run(&mut state, |_, _| false, State::write_now, State::discard);
                if refused.is_some() {
                    // the batch is refused as a whole: what Jira answers for a write of it that already went is not a receipt any more
                    state.writing.remove(w.wid());
                }
                if refused.is_none() && state.writing.contains_key(w.wid()) {
                    continue; // the one receipt of the batch waits for Jira
                }
                receipts.push((w.wid().to_string(), refused));
            }
        }
        state.make_drafts();
        receipts.extend(state.collect());
        state.ask();
        if peer.is_open() {
            state.sync(&mut peer)?;
        }
        // After the sync: whoever has the receipt can already read what it did.
        for (wid, refused) in receipts {
            peer.reply(&wid, refused)?;
        }
        if let Err(e) = peer.drive() {
            eprintln!("graphlink-jira: {e}");
        }
        if peer.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(opts.nap_ms));
    }
}

struct Site {
    eid: String,
    site: String,
    email: String,
    key_from: Option<String>,
    user: Option<String>,
    state: &'static str,
    error: Option<String>,
    observed_at: Option<f64>,
    /// The check whose answer counts; an older one is dropped.
    check: u64,
}

/// The answer of one check: its number, then the display name or why not.
type Answer = (u64, Result<String, String>);

/// A watched Issue or Search.
struct Watch {
    name: String,
    /// The query of a Search; an Issue has none.
    jql: Option<String>,
    due: Instant,
    /// The number of the request whose answer counts.
    flying: Option<u64>,
    data: Map<String, J>,
    ready: bool,
    error: Option<String>,
    observed_at: Option<f64>,
}

impl Watch {
    fn new(name: &str, jql: Option<String>) -> Watch {
        Watch {
            name: name.to_string(),
            jql,
            due: Instant::now(),
            flying: None,
            data: Map::new(),
            ready: false,
            error: None,
            observed_at: None,
        }
    }
}

/// What one fetch brought.
struct Fetched {
    /// Whether Jira answered at all.
    answered: bool,
    result: Result<Map<String, J>, String>,
}

struct State {
    ns: String,
    timeout: Duration,
    poll: Duration,
    max_watch: usize,
    max_results: usize,
    vault: Vault,
    /// The names of the Secret entities.
    secrets: BTreeSet<String>,
    site: Option<Site>,
    checks: u64,
    send: Sender<Answer>,
    results: Receiver<Answer>,
    /// The Issues and Searches, by entity id.
    watches: BTreeMap<String, Watch>,
    asked: u64,
    send_found: Sender<(u64, Fetched)>,
    found: Receiver<(u64, Fetched)>,
    /// The wids of the writes Jira has not answered yet: how many of its writes are out, and the first refusal Jira gave.
    writing: BTreeMap<String, (usize, Option<String>)>,
    /// The wid of the write (or the batch) being applied.
    now_wid: String,
    send_wrote: Sender<Wrote>,
    wrote: Receiver<Wrote>,
    /// The Comments and Transitions, by entity id.
    acts: BTreeMap<String, Act>,
    send_acted: Sender<Acted>,
    acted: Receiver<Acted>,
    /// The entities the seat is making prop by prop (its door writes the props one by one): made when a turn passes with no write to them.
    drafts: Drafts,
}

/// A Comment or a Transition: an entity of its own, attached to the Issue `issue`.
struct Act {
    /// "Comment" or "Transition".
    class: &'static str,
    /// The name of the entity, `<KEY>:<n>`.
    name: String,
    issue: String,
    /// The body of a Comment, or the status a Transition goes to.
    said: String,
    delivered: bool,
    result: Option<String>,
    /// The id Jira gave a Comment.
    id: Option<String>,
}

/// The entity id of an act, and what Jira answered: the id it gave (a comment) or why not.
type Acted = (String, Result<Option<String>, String>);

impl State {
    /// One write of the batch (or the plain write) being applied: its refusal, if any.
    fn write_now(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let wid = self.now_wid.clone();
        self.write(&wid, id, prop, value).err()
    }

    /// A refused batch takes back the entities it began prop by prop: their drafts (a write already sent to Jira cannot be taken back).
    fn discard(&mut self, id: &str) {
        self.drafts.forget(id);
    }

    /// One write of the graph. The error is the receipt's reason: it never repeats what was written.
    fn write(&mut self, wid: &str, id: &str, prop: &str, value: &J) -> Result<(), String> {
        let (class, name) = id
            .strip_prefix(self.ns.as_str())
            .and_then(|r| r.strip_prefix("::"))
            .and_then(|r| r.split_once(':'))
            .ok_or("no such entity")?;
        let delete = prop.is_empty() && value.is_null();
        if delete {
            self.drafts.forget(id);
        }
        // Written prop by prop (the seat's door makes an entity so): kept, the entity is made when the writes are over.
        if self.is_drafted(id, class, name, prop) {
            self.drafts.write(id, prop, value);
            return Ok(());
        }
        match class {
            "Secret" if delete => {
                self.delete_secret(id, name);
                Ok(())
            }
            "Site" if delete => {
                if self.site.as_ref().is_some_and(|s| s.eid == id) {
                    self.site = None;
                    self.restart();
                }
                Ok(())
            }
            "Issue" | "Search" if delete => {
                if let Some(watch) = self.watches.remove(id) {
                    // The acts on an Issue end with its watch.
                    self.acts.retain(|_, a| a.issue != watch.name || watch.jql.is_some());
                }
                Ok(())
            }
            "Comment" | "Transition" if delete => {
                self.acts.remove(id);
                Ok(())
            }
            "Secret" if prop.is_empty() => self.create_secret(id, name, props(value)?),
            "Site" if prop.is_empty() => self.create_site(id, props(value)?),
            "Issue" if prop.is_empty() => self.create_issue(id, name, props(value)?),
            "Search" if prop.is_empty() => self.create_search(id, name, props(value)?),
            "Comment" | "Transition" if prop.is_empty() => {
                let class = if class == "Comment" { "Comment" } else { "Transition" };
                self.create_act(id, class, name, props(value)?)
            }
            "Secret" if prop == "value" => self.write_value(id, name, value),
            "Site" => self.write_site(id, prop, value),
            "Search" if prop == "jql" => self.write_jql(id, value),
            "Secret" => Err("only value can be written; delete the entity to forget it".into()),
            "Search" => Err("only jql can be written; delete the entity to end the watch".into()),
            "Comment" | "Transition" => Err("an act is not edited: create another, or delete it".into()),
            "Issue" => self.edit_issue(wid, id, prop, value),
            _ => Err("nothing can be written here".into()),
        }
    }

    /// Whether a write of `prop` to the entity `id`, which is not made yet, is one of the writes that make it.
    fn is_drafted(&self, id: &str, class: &str, name: &str, prop: &str) -> bool {
        match class {
            "Secret" => prop == "value" && !self.secrets.contains(name),
            "Site" => matches!(prop, "site" | "email" | "key_from") && !self.site.as_ref().is_some_and(|s| s.eid == id),
            "Search" => prop == "jql" && !self.watches.contains_key(id),
            "Comment" => prop == "body" && !self.acts.contains_key(id),
            "Transition" => prop == "to" && !self.acts.contains_key(id),
            _ => false,
        }
    }

    /// The entities written prop by prop in an earlier turn and not since are made now, once, with what was written.
    /// A refusal cannot be said any more: the entity is made with the reason on it (a Site `error`, an act's `result`, a Search's `error`), or, for a Secret, without a value.
    fn make_drafts(&mut self) {
        for (id, props) in self.drafts.ready() {
            let Some((class, name)) = id.strip_prefix(self.ns.as_str()).and_then(|r| r.strip_prefix("::")).and_then(|r| r.split_once(':')).map(|(c, n)| (c.to_string(), n.to_string())) else { continue };
            let Err(why) = self.write("", &id, "", &json!({ "props": props })) else { continue };
            let hidden = self.hidden();
            let why = scrub(&why, &hidden);
            match class.as_str() {
                "Site" if self.site.is_none() => {
                    self.site = Some(Site { eid: id.clone(), site: String::new(), email: String::new(), key_from: None, user: None, state: "error", error: Some(why), observed_at: None, check: 0 });
                }
                "Search" => {
                    let mut watch = Watch::new(&name, Some(String::new()));
                    watch.error = Some(why);
                    self.watches.insert(id.clone(), watch);
                }
                "Comment" | "Transition" => {
                    let class = if class == "Comment" { "Comment" } else { "Transition" };
                    let issue = name.split_once(':').map_or("", |(i, _)| i).to_string();
                    self.acts.insert(id.clone(), Act { class, name: name.clone(), issue, said: String::new(), delivered: false, result: Some(why), id: None });
                }
                "Secret" => {
                    let _ = self.create_secret(&id, &name, Map::new());
                    eprintln!("graphlink-jira: {id}: {why}");
                }
                _ => eprintln!("graphlink-jira: {id}: {why}"),
            }
        }
    }

    fn stored(&self, name: &str) -> String {
        format!("{}.{name}", self.ns)
    }

    fn create_issue(&mut self, id: &str, name: &str, props: Map<String, J>) -> Result<(), String> {
        if !issue_key(name) {
            return Err("an Issue is named by its key, like PROJECT-123".into());
        }
        if !props.is_empty() {
            return Err("an Issue takes no props".into());
        }
        if self.watches.contains_key(id) {
            return Ok(());
        }
        if self.watches.values().filter(|w| w.jql.is_none()).count() >= self.max_watch {
            return Err(format!(
                "already watching {} issues, the most allowed (--max-watch)",
                self.max_watch
            ));
        }
        self.watches.insert(id.to_string(), Watch::new(name, None));
        Ok(())
    }

    fn create_search(&mut self, id: &str, name: &str, props: Map<String, J>) -> Result<(), String> {
        if props.keys().any(|k| k != "jql") {
            return Err("a Search takes only jql".into());
        }
        match props.get("jql") {
            None if self.watches.contains_key(id) => Ok(()),
            None => Err("a Search needs jql".into()),
            Some(v) if self.watches.contains_key(id) => self.write_jql(id, v),
            Some(v) => {
                let watch = Watch::new(name, Some(jql_text(v)?));
                self.watches.insert(id.to_string(), watch);
                Ok(())
            }
        }
    }

    /// A Comment or a Transition: taken at once, done on a thread of its own; what came of it is on the entity.
    fn create_act(
        &mut self,
        id: &str,
        class: &'static str,
        name: &str,
        props: Map<String, J>,
    ) -> Result<(), String> {
        let (issue, n) = name.split_once(':').ok_or("name it <KEY>:<n>, like ABC-1:1")?;
        if !issue_key(issue) || n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return Err("name it <KEY>:<n>, like ABC-1:1 (n is digits)".into());
        }
        let field = if class == "Comment" { "body" } else { "to" };
        if props.keys().any(|k| k != field) {
            return Err(format!("a {class} takes only {field}"));
        }
        if self.acts.contains_key(id) {
            return Ok(());
        }
        let said = match props.get(field).and_then(J::as_str) {
            Some(text) if !text.trim().is_empty() => text.to_string(),
            _ => return Err(format!("{field} must be a non-empty text")),
        };
        let issue_id = format!("{}::Issue:{issue}", self.ns);
        if !self.watches.get(&issue_id).is_some_and(|w| w.jql.is_none()) {
            return Err("no such Issue: watch it first".into());
        }
        let mut act = Act {
            class,
            name: name.to_string(),
            issue: issue.to_string(),
            said,
            delivered: false,
            result: None,
            id: None,
        };
        match self.send_act(id, &act) {
            Ok(()) => {}
            Err(why) => act.result = Some(why),
        }
        self.acts.insert(id.to_string(), act);
        Ok(())
    }

    /// Posts an act to Jira on its own thread.
    fn send_act(&mut self, id: &str, act: &Act) -> Result<(), String> {
        let key = self.key().map_err(str::to_string)?;
        let site = self.site.as_ref().ok_or(NO_SITE)?;
        let url = format!(
            "{}/rest/api/2/issue/{}",
            site.site.trim_end_matches('/'),
            act.issue
        );
        let auth = base64(format!("{}:{key}", site.email).as_bytes());
        let hidden = self.hidden();
        let timeout = self.timeout;
        let send = self.send_acted.clone();
        let (id, said, comment) = (id.to_string(), act.said.clone(), act.class == "Comment");
        std::thread::Builder::new()
            .spawn(move || {
                let answer = if comment {
                    post_comment(&url, &auth, &said, timeout)
                } else {
                    transit(&url, &auth, &said, timeout).map(|()| None)
                }
                .map_err(|why| shown(&why, &hidden));
                let _ = send.send((id, answer));
            })
            .map_err(|_| NO_THREAD.to_string())?;
        Ok(())
    }

    fn write_jql(&mut self, id: &str, value: &J) -> Result<(), String> {
        let watch = self.watches.get_mut(id).ok_or("no such Search")?;
        let jql = jql_text(value)?;
        if watch.jql.as_deref() != Some(jql.as_str()) {
            // What the old query found says nothing about the new one.
            *watch = Watch::new(&watch.name, Some(jql));
        }
        Ok(())
    }

    fn create_secret(
        &mut self,
        id: &str,
        name: &str,
        props: serde_json::Map<String, J>,
    ) -> Result<(), String> {
        if props.keys().any(|k| k != "value") {
            return Err("a Secret takes only value".into());
        }
        let value = match props.get("value") {
            None | Some(J::Null) => None,
            Some(v) => Some(secret_text(v)?),
        };
        let stored = self.stored(name);
        self.vault
            .create(&stored, None, now_s())
            .map_err(|e| scrub(&e, &value.iter().cloned().collect::<Vec<_>>()))?;
        self.secrets.insert(name.to_string());
        match value {
            Some(v) => self.write_value(id, name, &J::String(v)),
            None => {
                self.recheck_named(id);
                Ok(())
            }
        }
    }

    fn write_value(&mut self, id: &str, name: &str, value: &J) -> Result<(), String> {
        if !self.secrets.contains(name) {
            return Err("no such Secret".into());
        }
        let value = secret_text(value)?;
        let stored = self.stored(name);
        self.vault
            .write(&stored, &value, now_s())
            .map_err(|e| scrub(&e, std::slice::from_ref(&value)))?;
        self.recheck_named(id);
        Ok(())
    }

    fn delete_secret(&mut self, id: &str, name: &str) {
        if self.secrets.remove(name) {
            let stored = self.stored(name);
            self.vault.forget(&stored);
            self.recheck_named(id);
        }
    }

    fn recheck_named(&mut self, secret: &str) {
        if self
            .site
            .as_ref()
            .is_some_and(|s| s.key_from.as_deref() == Some(secret))
        {
            self.check();
        }
    }

    /// `value` as the id of a Secret entity that exists.
    fn secret_id(&self, value: &J) -> Result<String, String> {
        let prefix = format!("{}::Secret:", self.ns);
        value
            .as_str()
            .filter(|id| {
                id.strip_prefix(&prefix)
                    .is_some_and(|n| self.secrets.contains(n))
            })
            .map(str::to_string)
            .ok_or_else(|| "key_from must be the id of a Secret that exists".into())
    }

    fn create_site(
        &mut self,
        id: &str,
        props: serde_json::Map<String, J>,
    ) -> Result<(), String> {
        if self.site.as_ref().is_some_and(|s| s.eid != id) {
            return Err("there is already a Site: one per peer".into());
        }
        if props
            .keys()
            .any(|k| !matches!(k.as_str(), "site" | "email" | "key_from"))
        {
            return Err("a Site takes only site, email and key_from".into());
        }
        // Everything is checked before anything changes.
        let site = props.get("site").map(site_url).transpose()?;
        let email = props.get("email").map(email_text).transpose()?;
        let key_from = match props.get("key_from") {
            None | Some(J::Null) => None,
            Some(v) if v.as_str() == Some("") => None,
            Some(v) => Some(self.secret_id(v)?),
        };
        match &mut self.site {
            Some(old) => {
                if let Some(email) = email {
                    old.email = email;
                }
                match site {
                    Some(site) if site != old.site => {
                        old.site = site;
                        old.key_from = None;
                    }
                    _ => {
                        if key_from.is_some() {
                            old.key_from = key_from;
                        }
                    }
                }
            }
            None => {
                self.site = Some(Site {
                    eid: id.to_string(),
                    site: site.ok_or("a Site needs site")?,
                    email: email.ok_or("a Site needs email")?,
                    key_from,
                    user: None,
                    state: "checking",
                    error: None,
                    observed_at: None,
                    check: 0,
                });
            }
        }
        self.check();
        Ok(())
    }

    fn write_site(&mut self, id: &str, prop: &str, value: &J) -> Result<(), String> {
        if !self.site.as_ref().is_some_and(|s| s.eid == id) {
            return Err("no such Site".into());
        }
        let key_from = match prop {
            "key_from" => Some(self.secret_id(value)?),
            _ => None,
        };
        let site = self.site.as_mut().ok_or("no such Site")?;
        match prop {
            "site" => {
                site.site = site_url(value)?;
                site.key_from = None;
            }
            "email" => site.email = email_text(value)?,
            "key_from" => site.key_from = key_from,
            _ => return Err("only site, email and key_from can be written".into()),
        }
        self.check();
        Ok(())
    }

    /// Every key held, and its Basic form for the Site's email.
    fn hidden(&self) -> Vec<String> {
        let mut hidden = Vec::new();
        for name in &self.secrets {
            if let Some(key) = self.vault.value(&self.stored(name)) {
                if let Some(site) = &self.site {
                    hidden.push(base64(format!("{}:{key}", site.email).as_bytes()));
                }
                hidden.push(key);
            }
        }
        hidden
    }

    /// The key the Site sends, or why none can be sent.
    fn key(&self) -> Result<String, &'static str> {
        let site = self.site.as_ref().ok_or(NO_SITE)?;
        let id = site.key_from.as_deref().ok_or(NEEDS_KEY_FROM)?;
        let name = id.rsplit_once("Secret:").map_or("", |(_, n)| n);
        if !self.secrets.contains(name) {
            return Err("the Secret named by key_from was deleted");
        }
        self.vault
            .value(&self.stored(name))
            .ok_or("the Secret named by key_from has no value")
    }

    /// The Site or its key changed: what is in flight is dropped and everything is asked anew.
    fn restart(&mut self) {
        let now = Instant::now();
        for watch in self.watches.values_mut() {
            watch.flying = None;
            watch.due = now;
            watch.error = None;
        }
    }

    /// Asks Jira who the key is, on a thread of its own.
    fn check(&mut self) {
        self.restart();
        self.checks += 1;
        let check = self.checks;
        let key = self.key();
        let hidden = self.hidden();
        let Some(site) = &mut self.site else {
            return;
        };
        site.check = check;
        site.user = None;
        let key = match key {
            Ok(key) => key,
            Err(why) => {
                site.state = "error";
                site.error = Some(why.to_string());
                return;
            }
        };
        site.state = "checking";
        site.error = None;
        let url = format!("{}/rest/api/2/myself", site.site.trim_end_matches('/'));
        let auth = base64(format!("{}:{key}", site.email).as_bytes());
        let timeout = self.timeout;
        let send = self.send.clone();
        let spawned = std::thread::Builder::new().spawn(move || {
            let answer = myself(&url, &auth, timeout)
                .map(|user| shown(&user, &hidden))
                .map_err(|why| shown(&why, &hidden));
            // The peer may be gone by now: then nobody wants the answer.
            let _ = send.send((check, answer));
        });
        if spawned.is_err() {
            site.state = "error";
            site.error = Some(NO_THREAD.to_string());
        }
    }

    /// Starts the fetches that are due, one thread each and one at a time per watch.
    fn ask(&mut self) {
        if self.watches.is_empty() {
            return;
        }
        let key = self.key();
        let (site, key) = match (&self.site, key) {
            (Some(site), Ok(key)) => (site, key),
            (_, key) => {
                let why = key.err().unwrap_or(NO_SITE);
                for watch in self.watches.values_mut() {
                    watch.flying = None;
                    watch.error = Some(why.to_string());
                }
                return;
            }
        };
        let now = Instant::now();
        if !self
            .watches
            .values()
            .any(|w| w.flying.is_none() && w.due <= now)
        {
            return;
        }
        let base = site.site.trim_end_matches('/').to_string();
        let auth = base64(format!("{}:{key}", site.email).as_bytes());
        let hidden = self.hidden();
        let (timeout, max, poll) = (self.timeout, self.max_results, self.poll);
        for watch in self.watches.values_mut() {
            if watch.flying.is_some() || watch.due > now {
                continue;
            }
            self.asked += 1;
            let number = self.asked;
            watch.flying = Some(number);
            watch.due = now + poll;
            let (name, jql) = (watch.name.clone(), watch.jql.clone());
            let (base, auth, hidden) = (base.clone(), auth.clone(), hidden.clone());
            let send = self.send_found.clone();
            let spawned = std::thread::Builder::new().spawn(move || {
                let mut fetched = match jql {
                    Some(jql) => fetch_search(&base, &jql, max, &auth, timeout),
                    None => fetch_issue(&base, &name, &auth, timeout),
                };
                fetched.result = match fetched.result {
                    Ok(data) => Ok(data
                        .into_iter()
                        .map(|(prop, v)| (prop, clean(v, &hidden)))
                        .collect()),
                    Err(why) => Err(shown(&why, &hidden)),
                };
                let _ = send.send((number, fetched));
            });
            if spawned.is_err() {
                watch.flying = None;
                watch.error = Some(NO_THREAD.to_string());
            }
        }
    }

    /// Takes in the answers that have arrived.
    fn collect(&mut self) -> Vec<(String, Option<String>)> {
        let mut receipts = Vec::new();
        while let Ok((wid, id, answer)) = self.wrote.try_recv() {
            if let Some(watch) = self.watches.get_mut(&id) {
                // A read on its way may be from before the write.
                watch.flying = None;
                watch.due = Instant::now();
            }
            // a batch has one receipt, when every write of it that went to Jira is answered (the first refusal is its reason); one already refused as a whole has been answered
            let Some(slot) = self.writing.get_mut(&wid) else { continue };
            if let (Err(why), None) = (&answer, &slot.1) {
                slot.1 = Some(why.clone());
            }
            slot.0 -= 1;
            if slot.0 == 0 {
                let (_, refused) = self.writing.remove(&wid).unwrap_or_default();
                receipts.push((wid, refused));
            }
        }
        while let Ok((id, answer)) = self.acted.try_recv() {
            // An act deleted meanwhile has no one to tell.
            let Some(act) = self.acts.get_mut(&id) else {
                continue;
            };
            match answer {
                Ok(jira_id) => {
                    act.id = jira_id;
                    act.result = Some("ok".to_string());
                    act.delivered = true;
                }
                Err(why) => act.result = Some(why),
            }
            let issue = format!("{}::Issue:{}", self.ns, act.issue);
            if let Some(watch) = self.watches.get_mut(&issue) {
                watch.flying = None;
                watch.due = Instant::now();
            }
        }
        while let Ok((check, answer)) = self.results.try_recv() {
            let Some(site) = self.site.as_mut().filter(|s| s.check == check) else {
                continue;
            };
            site.observed_at = Some(now_s());
            match answer {
                Ok(user) => {
                    site.user = Some(user);
                    site.state = "ok";
                    site.error = None;
                }
                Err(why) => {
                    site.user = None;
                    site.state = "error";
                    site.error = Some(why);
                }
            }
        }
        while let Ok((number, fetched)) = self.found.try_recv() {
            let Some(watch) = self.watches.values_mut().find(|w| w.flying == Some(number)) else {
                continue;
            };
            watch.flying = None;
            if fetched.answered {
                watch.ready = true;
                watch.observed_at = Some(now_s());
            }
            match fetched.result {
                Ok(data) => {
                    watch.data = data;
                    watch.error = None;
                }
                Err(why) => {
                    if why == NO_ISSUE {
                        watch.data.clear();
                    }
                    watch.error = Some(why);
                }
            }
        }
        receipts
    }

    /// Sends one write of an Issue to Jira on its own thread.
    fn edit_issue(&mut self, wid: &str, id: &str, prop: &str, value: &J) -> Result<(), String> {
        let name = self.watches.get(id).ok_or("no such Issue")?.name.clone();
        let (field, value) = field_edit(prop, value)?;
        let key = self.key()?;
        let site = self.site.as_ref().ok_or(NO_SITE)?;
        let url = format!(
            "{}/rest/api/2/issue/{name}",
            site.site.trim_end_matches('/')
        );
        let auth = base64(format!("{}:{key}", site.email).as_bytes());
        let hidden = self.hidden();
        let timeout = self.timeout;
        let send = self.send_wrote.clone();
        let (asked, id) = (wid.to_string(), id.to_string());
        std::thread::Builder::new()
            .spawn(move || {
                let answer = apply(&url, &auth, field, value, timeout).map_err(|why| shown(&why, &hidden));
                let _ = send.send((asked, id, answer));
            })
            .map_err(|_| NO_THREAD.to_string())?;
        self.writing.entry(wid.to_string()).or_default().0 += 1;
        Ok(())
    }

    /// Publishes every entity with its META and retires what is gone.
    fn sync(&self, peer: &mut Peer) -> Result<(), String> {
        let mut live = Vec::new();
        self.publish(
            peer,
            &mut live,
            "About",
            "main",
            vec![("doc", json!(DOC)), ("text", json!(TEXT))],
            &[],
        );
        for name in &self.secrets {
            let readings = self.vault.props(&self.stored(name)).unwrap_or_default();
            let readings = readings
                .iter()
                .map(|(prop, v)| (prop.as_str(), v.clone()))
                .collect();
            self.publish(
                peer,
                &mut live,
                "Secret",
                name,
                readings,
                &["value"],
            );
        }
        let hidden = self.hidden();
        if let Some(site) = &self.site {
            let name = site.eid.split_once("Site:").map_or("", |(_, n)| n);
            // `state` goes last: who sees it change finds the rest already there.
            let readings = vec![
                ("site", json!(scrub(&site.site, &hidden))),
                ("email", json!(scrub(&site.email, &hidden))),
                ("key_from", json!(site.key_from)),
                ("user", json!(site.user.as_ref().map(|u| scrub(u, &hidden)))),
                (
                    "error",
                    json!(site.error.as_ref().map(|e| scrub(e, &hidden))),
                ),
                ("observed_at", json!(site.observed_at)),
                ("state", json!(site.state)),
            ];
            let setters = ["site", "email", "key_from"];
            self.publish(peer, &mut live, "Site", name, readings, &setters);
        }
        for watch in self.watches.values() {
            let (class, first, data, setters): (_, _, &[&str], &[&str]) = match &watch.jql {
                Some(jql) => (
                    "Search",
                    ("jql", json!(scrub(jql, &hidden))),
                    &SEARCH_DATA,
                    &["jql"],
                ),
                None => (
                    "Issue",
                    ("key", json!(watch.name)),
                    &ISSUE_DATA,
                    &["summary", "description", "labels"],
                ),
            };
            let mut readings = vec![first];
            for prop in data {
                let value = watch.data.get(*prop).cloned().unwrap_or(J::Null);
                readings.push((*prop, clean(value, &hidden)));
            }
            // `ready` goes last, like a Site's `state`.
            readings.push((
                "error",
                json!(watch.error.as_ref().map(|e| scrub(e, &hidden))),
            ));
            readings.push(("observed_at", json!(watch.observed_at)));
            readings.push(("ready", json!(watch.ready)));
            self.publish(peer, &mut live, class, &watch.name, readings, setters);
        }
        for act in self.acts.values() {
            // `delivered` goes last, like a Site's `state`.
            let mut readings = vec![
                ("issue", json!(act.issue)),
                (
                    if act.class == "Comment" { "body" } else { "to" },
                    json!(scrub(&act.said, &hidden)),
                ),
            ];
            if act.class == "Comment" {
                readings.push(("id", json!(act.id)));
            }
            readings.push((
                "result",
                json!(act.result.as_ref().map(|r| scrub(r, &hidden))),
            ));
            readings.push(("delivered", json!(act.delivered)));
            self.publish(peer, &mut live, act.class, &act.name, readings, &[]);
        }
        for gone in peer.nodes().into_iter().filter(|n| !live.contains(n)) {
            peer.retire(&gone)?;
        }
        Ok(())
    }

    /// A value the table cannot take is shown as null, and `error` (if the entity has one, and it
    /// comes later) says so. What fails is tried again at the next sync.
    fn publish(
        &self,
        peer: &mut Peer,
        live: &mut Vec<String>,
        class: &str,
        name: &str,
        readings: Vec<(&str, J)>,
        setters: &[&str],
    ) {
        let eid = format!("{}::{class}:{name}", self.ns);
        let meta_id = format!("{}::#meta:{class}:{name}", self.ns);
        let properties: Vec<&str> = readings.iter().map(|(prop, _)| *prop).collect();
        let setters: Vec<J> = setters
            .iter()
            .map(|s| json!({"name": s, "prop": s}))
            .collect();
        let meta = json!({"class": class, "parents": [class], "properties": properties,
                          "getters": [], "setters": setters});
        let mut lost: Vec<&str> = Vec::new();
        for (prop, value) in &readings {
            let told;
            let value = if *prop == "error" && !lost.is_empty() {
                told = json!(format!(
                    "too big for the graph's table: {}",
                    lost.join(", ")
                ));
                &told
            } else {
                value
            };
            if peer.publish(&eid, prop, value).is_err() {
                lost.push(*prop);
                let _ = peer.publish(&eid, prop, &J::Null);
            }
        }
        let _ = peer.publish(&meta_id, "meta", &meta);
        live.push(eid);
        live.push(meta_id);
    }
}

/// The props of a create.
fn props(value: &J) -> Result<serde_json::Map<String, J>, String> {
    let object = value.as_object().ok_or("a create takes {props: {...}}")?;
    match object.get("props") {
        None | Some(J::Null) => Ok(Default::default()),
        Some(J::Object(props)) => Ok(props.clone()),
        Some(_) => Err("props must be an object".into()),
    }
}

fn secret_text(value: &J) -> Result<String, String> {
    value
        .as_str()
        .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
        .map(str::to_string)
        .ok_or_else(|| "value must be a non-empty string without control characters".into())
}

fn email_text(value: &J) -> Result<String, String> {
    value
        .as_str()
        .filter(|v| {
            !v.is_empty() && v.len() <= SHOWN && !v.chars().any(|c| c.is_control() || c == ':')
        })
        .map(str::to_string)
        .ok_or_else(|| "email must be an email address".into())
}

fn jql_text(value: &J) -> Result<String, String> {
    value
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= JQL_MAX)
        .map(str::to_string)
        .ok_or_else(|| format!("jql must be a non-empty string of at most {JQL_MAX} bytes"))
}

/// Whether `name` is an issue key, like PROJECT-123.
fn issue_key(name: &str) -> bool {
    name.split_once('-').is_some_and(|(project, number)| {
        project.starts_with(|c: char| c.is_ascii_uppercase())
            && project
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
    })
}

/// A base URL the key may be sent to: `https`, or plain `http` to this machine; no user info.
fn site_url(value: &J) -> Result<String, String> {
    let refused = || {
        "site must be an https:// base URL (http only for 127.0.0.1, localhost, [::1]), \
         without user info, query or fragment"
            .to_string()
    };
    let url = value.as_str().ok_or_else(refused)?;
    if url.len() > SHOWN
        || !url.bytes().all(|b| b.is_ascii_graphic())
        || url.contains(['@', '?', '#', '\\'])
    {
        return Err(refused());
    }
    let (plain, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(rest), _) => (false, rest),
        (_, Some(rest)) => (true, rest),
        _ => return Err(refused()),
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let end = if authority.starts_with('[') {
        authority.find(']').ok_or_else(refused)? + 1
    } else {
        authority.find(':').unwrap_or(authority.len())
    };
    let (host, port) = authority.split_at(end);
    let port_ok = port.is_empty()
        || port
            .strip_prefix(':')
            .is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok());
    let host_ok = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(v6) => v6.parse::<std::net::Ipv6Addr>().is_ok(),
        None => {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        }
    };
    let local = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    if !port_ok || !host_ok || (plain && !local) {
        return Err(refused());
    }
    Ok(url.to_string())
}

/// An agent for one request. No redirect is followed.
fn agent(url: &str, timeout: Duration) -> ureq::Agent {
    let mut config = ureq::Agent::config_builder()
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_global(Some(timeout));
    if url.starts_with("http://") {
        // Loopback in the clear must not go through a proxy of the environment.
        config = config.proxy(None);
    }
    config.build().into()
}

/// The status and the JSON body (null if it is none).
fn answer(
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<(u16, J), String> {
    let mut response = response.map_err(|e| format!("no answer from Jira: {e}"))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("cannot read Jira's answer (HTTP {status}): {e}"))?;
    Ok((status, serde_json::from_str(&body).unwrap_or(J::Null)))
}

/// One `GET`.
fn get(url: &str, auth: &str, timeout: Duration) -> Result<(u16, J), String> {
    answer(
        agent(url, timeout)
            .get(url)
            .header("Authorization", &format!("Basic {auth}"))
            .header("Accept", "application/json")
            .call(),
    )
}

/// One `PUT` (or `POST`) of a JSON body.
fn deliver(
    put: bool,
    url: &str,
    auth: &str,
    body: &J,
    timeout: Duration,
) -> Result<(u16, J), String> {
    let agent = agent(url, timeout);
    let request = if put { agent.put(url) } else { agent.post(url) };
    answer(
        request
            .header("Authorization", &format!("Basic {auth}"))
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .send(body.to_string()),
    )
}

/// The wid of a write, the entity id and Jira's answer.
type Wrote = (String, String, Result<(), String>);

/// The field write asked for. An error never repeats the value.
fn field_edit(prop: &str, value: &J) -> Result<(&'static str, J), String> {
    let text = || {
        value
            .as_str()
            .map(|_| value.clone())
            .ok_or_else(|| format!("{prop} must be a text"))
    };
    match prop {
        "summary" => Ok(("summary", text()?)),
        "description" => Ok(("description", text()?)),
        "labels" => match value.as_array() {
            Some(list) if list.iter().all(J::is_string) => Ok(("labels", value.clone())),
            _ => Err("labels must be a list of texts".into()),
        },
        _ => Err(
            "only summary, description and labels can be written; a comment is a jira::Comment, a status change a jira::Transition"
                .into(),
        ),
    }
}

/// A write is done only if Jira answered 2xx.
fn done((status, body): (u16, J)) -> Result<J, String> {
    if (200..300).contains(&status) {
        Ok(body)
    } else {
        Err(said(status, &body))
    }
}

/// Asks Jira to set one field of the issue at `url`.
fn apply(url: &str, auth: &str, field: &str, value: J, timeout: Duration) -> Result<(), String> {
    let body = json!({ "fields": { field: value } });
    done(deliver(true, url, auth, &body, timeout)?)?;
    Ok(())
}

/// `POST <issue>/comment`: the id Jira gave the comment.
fn post_comment(
    url: &str,
    auth: &str,
    body: &str,
    timeout: Duration,
) -> Result<Option<String>, String> {
    let url = format!("{url}/comment");
    let made = done(deliver(false, &url, auth, &json!({ "body": body }), timeout)?)?;
    Ok(made["id"].as_str().map(str::to_string))
}

/// Moves the issue at `url` to the status named `name`: the transition that leads there is looked up and run.
fn transit(url: &str, auth: &str, name: &str, timeout: Duration) -> Result<(), String> {
    let url = format!("{url}/transitions");
    let (status, body) = get(&url, auth, timeout)?;
    if status != 200 {
        return Err(said(status, &body));
    }
    let all = body["transitions"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let Some(found) = all.iter().find(|t| t["to"]["name"] == name) else {
        let names: Vec<String> = all
            .iter()
            .filter_map(|t| t["to"]["name"].as_str())
            .map(|n| format!("\"{n}\""))
            .collect();
        return Err(if names.is_empty() {
            "the issue cannot go to any status".into()
        } else {
            format!(
                "the issue cannot go to that status; it can go to: {}",
                names.join(", ")
            )
        });
    };
    let body = json!({ "transition": { "id": found["id"] } });
    done(deliver(false, &url, auth, &body, timeout)?)?;
    Ok(())
}

/// What Jira said when it did not answer 200.
fn said(status: u16, body: &J) -> String {
    let mut said: Vec<String> = body["errorMessages"]
        .as_array()
        .map(|a| a.iter().filter_map(J::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    if let Some(errors) = body["errors"].as_object() {
        said.extend(
            errors
                .iter()
                .filter_map(|(field, why)| Some(format!("{field}: {}", why.as_str()?))),
        );
    }
    if said.is_empty() {
        format!("Jira answered HTTP {status}")
    } else {
        format!("Jira answered HTTP {status}: {}", said.join("; "))
    }
}

/// `GET /rest/api/2/myself`: the display name.
fn myself(url: &str, auth: &str, timeout: Duration) -> Result<String, String> {
    let (status, body) = get(url, auth, timeout)?;
    if status != 200 {
        return Err(said(status, &body));
    }
    body["displayName"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "Jira answered without a displayName".into())
}

/// `GET /rest/api/2/issue/<KEY>`: the readings of an Issue.
fn fetch_issue(base: &str, key: &str, auth: &str, timeout: Duration) -> Fetched {
    let url = format!("{base}/rest/api/2/issue/{key}");
    let (status, body) = match get(&url, auth, timeout) {
        Ok(answer) => answer,
        Err(why) => {
            return Fetched {
                answered: false,
                result: Err(why),
            }
        }
    };
    let fields = &body["fields"];
    let result = if status == 404 {
        Err(NO_ISSUE.to_string())
    } else if status != 200 {
        Err(said(status, &body))
    } else if !fields.is_object() {
        Err("Jira answered without the issue's fields".to_string())
    } else {
        let comments: Vec<J> = fields["comment"]["comments"]
            .as_array()
            .map(|all| {
                all.iter()
                    .map(|c| {
                        json!({"id": c["id"], "author": c["author"]["displayName"],
                               "created": c["created"], "body": c["body"]})
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut data = Map::new();
        for (prop, value) in [
            ("summary", fields["summary"].clone()),
            ("description", fields["description"].clone()),
            ("status", fields["status"]["name"].clone()),
            ("type", fields["issuetype"]["name"].clone()),
            ("priority", fields["priority"]["name"].clone()),
            ("assignee", fields["assignee"]["displayName"].clone()),
            ("reporter", fields["reporter"]["displayName"].clone()),
            ("labels", fields["labels"].clone()),
            ("comments", J::Array(comments)),
            ("created", fields["created"].clone()),
            ("updated", fields["updated"].clone()),
            ("url", json!(format!("{base}/browse/{key}"))),
        ] {
            data.insert(prop.to_string(), value);
        }
        Ok(data)
    };
    Fetched {
        answered: true,
        result,
    }
}

/// `GET /rest/api/2/search/jql`: the first `max` keys, in Jira's order.
fn fetch_search(base: &str, jql: &str, max: usize, auth: &str, timeout: Duration) -> Fetched {
    let url = format!(
        "{base}/rest/api/2/search/jql?jql={}&maxResults={max}&fields=key",
        encode(jql)
    );
    let (status, body) = match get(&url, auth, timeout) {
        Ok(answer) => answer,
        Err(why) => {
            return Fetched {
                answered: false,
                result: Err(why),
            }
        }
    };
    let result = match body["issues"].as_array() {
        _ if status != 200 => Err(said(status, &body)),
        None => Err("Jira answered without issues".to_string()),
        Some(issues) => {
            let keys: Vec<&str> = issues
                .iter()
                .filter_map(|i| i["key"].as_str())
                .take(max)
                .collect();
            let more = issues.len() > max
                || body["isLast"].as_bool() == Some(false)
                || body["nextPageToken"].is_string();
            let mut data = Map::new();
            data.insert("keys".to_string(), json!(keys));
            data.insert("more".to_string(), json!(more));
            Ok(data)
        }
    };
    Fetched {
        answered: true,
        result,
    }
}

/// `text` as a query value: all but the unreserved bytes percent-encoded.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// `value` with every hidden string blanked out of every string in it.
fn clean(value: J, hidden: &[String]) -> J {
    match value {
        J::String(s) => J::String(scrub(&s, hidden)),
        J::Array(all) => J::Array(all.into_iter().map(|v| clean(v, hidden)).collect()),
        J::Object(all) => J::Object(
            all.into_iter()
                .map(|(k, v)| (k, clean(v, hidden)))
                .collect(),
        ),
        other => other,
    }
}

/// `text` with every hidden string blanked out.
fn scrub(text: &str, hidden: &[String]) -> String {
    let mut hidden: Vec<&String> = hidden.iter().filter(|h| !h.is_empty()).collect();
    hidden.sort_by_key(|h| std::cmp::Reverse(h.len()));
    hidden
        .iter()
        .fold(text.to_string(), |t, h| t.replace(h.as_str(), HIDDEN))
}

/// Scrubbed first and cut after, so no part of a key is left at the cut.
fn shown(text: &str, hidden: &[String]) -> String {
    scrub(text, hidden).chars().take(SHOWN).collect()
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut three = [0u8; 3];
        three[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from_be_bytes([0, three[0], three[1], three[2]]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn now_s() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn said_reports_field_errors() {
        let text = said(
            400,
            &json!({ "errorMessages": [], "errors": { "summary": "too long" } }),
        );
        assert!(text.contains("summary: too long"), "{text}");
    }
}
