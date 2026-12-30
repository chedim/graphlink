//! Git as entities of the fs peer (docs/git-and-diff.md): the host's own `git` (a list of words, no shell) run on the repositories under the peer's root.
//! A repository is read on a thread, on the peer's turns, and what it read is published as it changes; a write is a job of its repository, run on a thread, one after the other, and its outcome is on the entity written to.
//! Commit, Tree and Blob (and At, History, Change) are read when asked: created by the seat, and taken away when deleted. Nothing here holds a token: git's own credentials and transport are used.
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use crate::watch::Watch;

pub type Props = Vec<(String, J)>;
pub type Nodes = Vec<(String, Props)>;
/// The pids of the running git, and how many gits were run (a count the tests read: a quiet repository is not read).
#[derive(Default)]
pub struct Track { pids: Mutex<HashSet<u32>>, runs: std::sync::atomic::AtomicUsize }
type Tracker = Arc<Track>;
type Cache = Arc<Mutex<HashMap<String, Props>>>;

/// The classes of git; the bridge hands every write to them here.
pub const CLASSES: [&str; 10] = ["Repo", "Ref", "Commit", "Tree", "Blob", "Work", "At", "History", "Change", "Remote"];

fn set(p: &mut Props, k: &str, v: J) { if let Some(x) = p.iter_mut().find(|(n, _)| n == k) { x.1 = v; } else { p.push((k.into(), v)); } }

/// Runs the host's git in `cwd`; the child's pid is kept while it runs so that the peer can stop it when it ends. `Err` is what git said when it failed.
fn run(t: &Tracker, cwd: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let (ok, out, said) = run3(t, cwd, args);
    if ok { Ok(out) } else { Err(said) }
}
/// (succeeded, stdout, what git said: stdout and stderr, trimmed)
fn run3(t: &Tracker, cwd: &Path, args: &[&str]) -> (bool, Vec<u8>, String) {
    let child = Command::new("git").args(args).current_dir(cwd).env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let child = match child { Ok(c) => c, Err(e) => return (false, vec![], format!("cannot run git: {e}")) };
    let pid = child.id();
    t.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    t.pids.lock().unwrap_or_else(|e| e.into_inner()).insert(pid);
    let out = child.wait_with_output();
    t.pids.lock().unwrap_or_else(|e| e.into_inner()).remove(&pid);
    match out {
        Ok(o) => {
            let mut said = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if !err.is_empty() { if !said.is_empty() { said.push('\n'); } said.push_str(&err); }
            (o.status.success(), o.stdout, said)
        }
        Err(e) => (false, vec![], format!("git: {e}")),
    }
}
fn text(b: Vec<u8>) -> String { String::from_utf8_lossy(&b).trim().to_string() }
fn is_sha(s: &str) -> bool { (4..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit()) }
fn plain(s: &str) -> bool { !s.is_empty() && !s.starts_with('-') }

/// A relative path under the root (no `..`, not absolute); `.` is the root.
pub fn rel_ok(rel: &str) -> Result<(), String> {
    let p = Path::new(rel);
    if rel.is_empty() || p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) { return Err(format!("refused: {rel:?} is outside the root (a path is relative to it, with no ..)")); }
    Ok(())
}

enum Job { Clone(String), RefSet(String, String), RefDel(String), Stage(Vec<String>), Commit(String), Push { remote: String, name: String, force: bool }, Fetch(String), RemoteUrl(String, String) }

#[derive(Default)]
struct Outcome { receipts: Vec<(String, Props)>, drop: Vec<String>, ask: Vec<String>, clone_error: Option<String> }

enum Done { Refreshed { repo: String, gen: u64, result: Result<(Props, Nodes), String> }, Job { repo: String, out: Outcome } }

struct Repo {
    rel: String,
    abs: PathBuf,
    /// where the watcher says the repository is (the root as the disk spells it) and the git dirs that are not inside it
    cabs: PathBuf,
    gitdirs: Vec<PathBuf>,
    /// something changed on the disk (or was asked) since the last reading: the repository is read once more
    dirty: bool,
    watch_error: String,
    url_asked: String,
    state: String,
    error: String,
    clone_error: String,
    cloning: bool,
    gen: u64,
    refreshing: bool,
    busy: bool,
    queue: VecDeque<Job>,
    extra: Props,
    snap: Nodes,
    receipts: BTreeMap<String, Props>,
    /// what the seat asked for: `Class:rest` of the entity -> the props it wrote (History's bounds)
    asked: BTreeMap<String, Props>,
    cache: Cache,
}

pub struct Git {
    ns: String,
    root: PathBuf,
    canon: PathBuf,
    repos: BTreeMap<String, Repo>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    pids: Tracker,
}

impl Drop for Git {
    /// A peer exits gracefully: the git it started is stopped.
    fn drop(&mut self) { for pid in self.pids.pids.lock().unwrap_or_else(|e| e.into_inner()).iter() { unsafe { libc_kill(*pid as i32) }; } }
}
unsafe fn libc_kill(pid: i32) { extern "C" { fn kill(pid: i32, sig: i32) -> i32; } kill(pid, 15); }

impl Git {
    pub fn new(ns: &str, root: PathBuf) -> Git { let (tx, rx) = channel(); Git { ns: ns.to_string(), canon: root.canonicalize().unwrap_or_else(|_| root.clone()), root, repos: BTreeMap::new(), tx, rx, pids: Arc::new(Track::default()) } }

    /// How many times git was run by this peer.
    pub fn runs(&self) -> usize { self.pids.runs.load(std::sync::atomic::Ordering::SeqCst) }

    fn id(&self, class: &str, rest: &str) -> String { format!("{}::{class}:{rest}", self.ns) }

    /// The class and the rest of an id that is a git entity of this peer.
    pub fn parse<'a>(&self, id: &'a str) -> Option<(&'static str, &'a str)> {
        let rest = id.strip_prefix(&format!("{}::", self.ns))?;
        let (class, key) = rest.split_once(':')?;
        CLASSES.iter().find(|c| **c == class).map(|c| (*c, key))
    }

    /// A write of a git entity: `None` accepted (the outcome comes on the entity), `Some(why)` refused as a write.
    pub fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let Some((class, key)) = self.parse(id) else { return Some(format!("{id} is not a git entity")) };
        let (r, rest) = match key.split_once(':') { Some((r, rest)) => (r, Some(rest)), None => (key, None) };
        if r.is_empty() { return Some(format!("{id}: the key starts with the name of a repository")); }
        let created = |v: &J| -> Option<J> { if prop.is_empty() && !v.is_null() { Some(v.get("props").cloned().unwrap_or(json!({}))) } else { None } };
        match class {
            "Repo" => {
                if rest.is_some() { return Some(format!("{id}: a repository's name has no `:`")); }
                self.repo_write(r, prop, value, created(value))
            }
            _ => {
                if !self.repos.contains_key(r) { return Some(format!("{id}: no repository {r} (create {}::Repo:{r} with its path)", self.ns)); }
                let ns = self.ns.clone();
                match class {
                    "Ref" => {
                        let Some(name) = rest else { return Some(format!("{id}: a ref is {ns}::Ref:{r}:<name>, e.g. heads/main")) };
                        match (prop, value) {
                            ("", v) if v.is_null() => { self.push(r, Job::RefDel(name.into())); None }
                            _ => {
                                let target = if prop == "target" { Some(value.clone()) } else { created(value).and_then(|p| p.get("target").cloned()) };
                                let Some(t) = target else { return Some(format!("{id}.{prop} is not writable: only `target` is (and deleting the entity deletes the ref)")) };
                                if !(name.starts_with("heads/") || name.starts_with("tags/")) { return Some(format!("{id}: only heads/<branch> and tags/<tag> are written (a remote ref is made by a fetch)")); }
                                let Some(c) = t.as_str() else { return Some(format!("{id}.target is the id of a Commit")) };
                                self.push(r, Job::RefSet(name.into(), c.strip_prefix(&format!("{ns}::Commit:{r}:")).unwrap_or(c).to_string())); None
                            }
                        }
                    }
                    "Work" => {
                        if rest.is_some() { return Some(format!("{id}: the working tree is {ns}::Work:{r}")); }
                        let mut writes: Vec<(String, J)> = vec![];
                        if let Some(p) = created(value) { for k in ["stage", "commit"] { if let Some(v) = p.get(k) { writes.push((k.into(), v.clone())); } } } else { writes.push((prop.into(), value.clone())); }
                        for (k, v) in &writes {
                            match (k.as_str(), v) {
                                ("stage", J::Array(a)) if a.iter().all(|x| x.as_str().is_some()) && !a.is_empty() => {}
                                ("stage", _) => return Some(format!("{id}.stage is a list of paths")),
                                ("commit", J::String(m)) if !m.is_empty() => {}
                                ("commit", _) => return Some(format!("{id}.commit is a message")),
                                _ => return Some(format!("{id}.{k} is not writable: only `stage` and `commit` are")),
                            }
                        }
                        for (k, v) in writes {
                            if k == "stage" { self.push(r, Job::Stage(v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect())); } else { self.push(r, Job::Commit(v.as_str().unwrap().to_string())); }
                        }
                        None
                    }
                    "Remote" => {
                        let Some(name) = rest.filter(|n| plain(n)) else { return Some(format!("{id}: a remote is {ns}::Remote:{r}:<name>")) };
                        let mut writes: Vec<(String, J)> = vec![];
                        if let Some(p) = created(value) { for k in ["url", "push", "fetch"] { if let Some(v) = p.get(k) { writes.push((k.into(), v.clone())); } } } else if prop.is_empty() { return Some(format!("{id} is not deleted here (it is git's remote)")); } else { writes.push((prop.into(), value.clone())); }
                        for (k, v) in &writes {
                            match (k.as_str(), v) {
                                ("url", J::String(u)) if plain(u) => self.push(r, Job::RemoteUrl(name.into(), u.clone())),
                                ("url", _) => return Some(format!("{id}.url is the url of the remote")),
                                ("fetch", J::Bool(true)) => self.push(r, Job::Fetch(name.into())),
                                ("fetch", _) => return Some(format!("{id}.fetch is written true")),
                                ("push", v) => {
                                    let (rf, force) = match v { J::String(s) => (s.clone(), false), J::Object(_) => (v.get("ref").and_then(J::as_str).unwrap_or("").to_string(), v.get("force") == Some(&json!(true))), _ => (String::new(), false) };
                                    let Some(refname) = rf.strip_prefix(&format!("{ns}::Ref:{r}:")).filter(|n| n.starts_with("heads/") || n.starts_with("tags/")) else { return Some(format!("{id}.push is the id of a {ns}::Ref:{r}:heads/<branch> (or tags/<tag>), or {{ref, force}}")) };
                                    self.push(r, Job::Push { remote: name.into(), name: refname.into(), force });
                                }
                                _ => return Some(format!("{id}.{k} is not writable: only `url`, `push` and `fetch` are")),
                            }
                        }
                        None
                    }
                    "Commit" | "Tree" | "Blob" => {
                        let Some(sha) = rest.filter(|s| is_sha(s)) else { return Some(format!("{id}: the key is {r}:<sha>")) };
                        self.ask(r, class, sha, prop, value)
                    }
                    "At" | "History" | "Change" => {
                        let Some(rest) = rest.filter(|s| plain(s)) else { return Some(format!("{id}: the key is {r}:<{}>", match class { "At" => "when", "History" => "path", _ => "from>:<to" })) };
                        if class == "Change" && rest.split(':').filter(|x| plain(x)).count() != 2 { return Some(format!("{id}: the key is {r}:<from>:<to>")); }
                        if class == "History" && matches!(prop, "from" | "to") {
                            let Some(v) = value.as_str() else { return Some(format!("{id}.{prop} is a time")) };
                            let rp = self.repos.get_mut(r).unwrap();
                            let e = rp.asked.entry(format!("History:{rest}")).or_default();
                            set(e, prop, json!(v)); rp.dirty = true; return None;
                        }
                        self.ask(r, class, rest, prop, value)
                    }
                    _ => Some(format!("{id} is not writable")),
                }
            }
        }
    }

    /// Asking for an object (or a time entity): creating it reads it; deleting it takes it away.
    fn ask(&mut self, r: &str, class: &str, rest: &str, prop: &str, value: &J) -> Option<String> {
        let id = self.id(class, &format!("{r}:{rest}"));
        let rp = self.repos.get_mut(r).unwrap();
        let k = format!("{class}:{rest}");
        if prop.is_empty() && value.is_null() { rp.asked.remove(&k); rp.dirty = true; rp.cache.lock().unwrap_or_else(|e| e.into_inner()).remove(&k); return None; }
        if !prop.is_empty() && !(class == "History") { return Some(format!("{id}.{prop} is not writable: it is read; create the entity to read it")); }
        let mut p: Props = vec![];
        if let Some(o) = value.get("props").and_then(J::as_object) { for (a, b) in o { p.push((a.clone(), b.clone())); } }
        rp.asked.entry(k).or_insert(p);
        rp.dirty = true;
        None
    }

    fn repo_write(&mut self, r: &str, prop: &str, value: &J, created: Option<J>) -> Option<String> {
        let ns = self.ns.clone();
        if prop.is_empty() && value.is_null() { self.repos.remove(r); return None; }
        let mut writes: Vec<(String, J)> = vec![];
        if let Some(p) = &created { for k in ["path", "url"] { if let Some(v) = p.get(k) { writes.push((k.into(), v.clone())); } } if writes.is_empty() { return Some(format!("{ns}::Repo:{r}: give the Repo its path")); } }
        else { writes.push((prop.into(), value.clone())); }
        for (k, v) in &writes {
            match (k.as_str(), v) {
                ("path", J::String(p)) => if let Err(why) = rel_ok(p) { return Some(why); },
                ("path", _) => return Some(format!("{ns}::Repo:{r}.path is a path relative to the root")),
                ("url", J::String(u)) if plain(u) => { if !self.repos.contains_key(r) && !writes.iter().any(|(k, _)| k == "path") { return Some(format!("{ns}::Repo:{r}: write its path first")); } }
                ("url", _) => return Some(format!("{ns}::Repo:{r}.url is the url to clone")),
                _ => return Some(format!("{ns}::Repo:{r}.{k} is not writable: only `path` and `url` are")),
            }
        }
        for (k, v) in writes {
            let s = v.as_str().unwrap().to_string();
            if k == "path" {
                let abs = if s == "." { self.root.clone() } else { self.root.join(&s) };
                let same = self.repos.get(r).map_or(false, |x| x.rel == s);
                let cabs = if s == "." { self.canon.clone() } else { self.canon.join(&s) };
                if !same { self.repos.insert(r.to_string(), Repo { rel: s, cabs, abs, gitdirs: vec![], dirty: true, watch_error: String::new(), url_asked: String::new(), state: String::new(), error: String::new(), clone_error: String::new(), cloning: false, gen: 0, refreshing: false, busy: false, queue: VecDeque::new(), extra: vec![], snap: vec![], receipts: BTreeMap::new(), asked: BTreeMap::new(), cache: Arc::new(Mutex::new(HashMap::new())) }); }
            } else {
                let rp = self.repos.get_mut(r).unwrap();
                rp.url_asked = s.clone(); rp.cloning = true; rp.clone_error.clear();
                rp.queue.push_back(Job::Clone(s));
            }
        }
        None
    }

    fn push(&mut self, r: &str, j: Job) { if let Some(rp) = self.repos.get_mut(r) { rp.queue.push_back(j); } }

    /// One turn: take what the threads finished, start what is due (the next job of each repository, a reading of it), and say what the repositories are now.
    pub fn nodes(&mut self, watch: &mut Watch, events: &[PathBuf]) -> Nodes {
        for ev in events { for rp in self.repos.values_mut() { if ev.starts_with(&rp.cabs) || rp.gitdirs.iter().any(|g| ev.starts_with(g)) { rp.dirty = true; } } }
        while let Ok(d) = self.rx.try_recv() {
            match d {
                Done::Refreshed { repo, gen, result } => if let Some(rp) = self.repos.get_mut(&repo) {
                    rp.refreshing = false;
                    if gen != rp.gen { continue; }
                    match result {
                        Ok((extra, snap)) => { rp.state = "ready".into(); rp.error.clear(); rp.extra = extra; rp.snap = snap; }
                        Err(why) => { rp.state = "absent".into(); rp.error = why; rp.extra = vec![]; rp.snap = vec![]; }
                    }
                },
                Done::Job { repo, out } => if let Some(rp) = self.repos.get_mut(&repo) {
                    rp.busy = false; rp.gen += 1; rp.dirty = true;
                    for (eid, p) in out.receipts { let e = rp.receipts.entry(eid).or_default(); for (k, v) in p { set(e, &k, v); } }
                    for eid in out.drop { rp.receipts.remove(&eid); }
                    for k in out.ask { rp.asked.entry(k).or_default(); }
                    if let Some(e) = out.clone_error { rp.clone_error = e; }
                    if rp.queue.iter().all(|j| !matches!(j, Job::Clone(_))) { rp.cloning = false; }
                },
            }
        }
        let ns = self.ns.clone();
        for (r, rp) in self.repos.iter_mut() {
            if !rp.busy { if let Some(job) = rp.queue.pop_front() {
                rp.busy = true;
                let (tx, t, abs, root, ns, r) = (self.tx.clone(), self.pids.clone(), rp.abs.clone(), self.root.clone(), ns.clone(), r.clone());
                std::thread::spawn(move || { let out = do_job(&t, &ns, &r, &abs, &root, job); let _ = tx.send(Done::Job { repo: r, out }); });
            } }
            if rp.dirty && !rp.refreshing && !rp.cloning {
                rp.dirty = false;
                rp.watch_error = rp.watch(watch);
                rp.refreshing = true;
                let (tx, t, abs, ns, r, asked, cache, gen) = (self.tx.clone(), self.pids.clone(), rp.abs.clone(), ns.clone(), r.clone(), rp.asked.clone(), rp.cache.clone(), rp.gen);
                std::thread::spawn(move || { let result = refresh(&t, &ns, &r, &abs, &asked, &cache); let _ = tx.send(Done::Refreshed { repo: r, gen, result }); });
            }
        }
        let mut out: Nodes = vec![];
        for (r, rp) in &self.repos {
            let mut m: BTreeMap<String, Props> = BTreeMap::new();
            let mut order: Vec<String> = vec![];
            let mut add = |m: &mut BTreeMap<String, Props>, eid: String, p: Props| { if !m.contains_key(&eid) { order.push(eid.clone()); } m.insert(eid, p); };
            let state = if rp.cloning { "cloning".to_string() } else { rp.state.clone() };
            let mut rprops: Props = vec![("path".into(), json!(rp.rel))];
            if !state.is_empty() { rprops.push(("state".into(), json!(state))); let err = if rp.state == "absent" && !rp.clone_error.is_empty() { rp.clone_error.clone() } else if state == "cloning" { String::new() } else { rp.error.clone() }; let err = if err.is_empty() { rp.watch_error.clone() } else { err }; rprops.push(("error".into(), json!(err))); }
            for (k, v) in &rp.extra { set(&mut rprops, k, v.clone()); }
            if !rp.extra.iter().any(|(k, _)| k == "url") && !rp.url_asked.is_empty() { set(&mut rprops, "url", json!(rp.url_asked)); }
            add(&mut m, format!("{ns}::Repo:{r}"), rprops);
            for (eid, p) in &rp.snap { add(&mut m, eid.clone(), p.clone()); }
            for (eid, p) in &rp.receipts { let mut base = m.get(eid).cloned().unwrap_or_default(); for (k, v) in p { set(&mut base, k, v.clone()); } add(&mut m, eid.clone(), base); }
            for eid in order { let p = m.remove(&eid).unwrap(); out.push((eid, p)); }
        }
        out
    }
}

impl Repo {
    /// Watches the working tree and the git dir (when it is elsewhere: a linked worktree, a submodule); what could not be watched is the answer.
    fn watch(&mut self, w: &mut Watch) -> String {
        if let Ok(c) = self.abs.canonicalize() { self.cabs = c; }
        let mut errs: Vec<String> = vec![];
        let mut dirs: Vec<PathBuf> = vec![];
        let dotgit = self.abs.join(".git");
        if dotgit.is_file() {
            if let Some(g) = std::fs::read_to_string(&dotgit).ok().and_then(|t| t.trim().strip_prefix("gitdir:").map(|g| g.trim().to_string())) {
                let g = self.abs.join(g);
                let common = std::fs::read_to_string(g.join("commondir")).ok().map(|c| g.join(c.trim()));
                for d in std::iter::once(g).chain(common) { dirs.push(d.canonicalize().unwrap_or(d)); }
            }
        }
        if let Err(e) = w.ensure(&self.cabs, true) { errs.push(e); }
        for d in &dirs { if !d.starts_with(&self.cabs) { if let Err(e) = w.ensure(d, true) { errs.push(e); } } }
        self.gitdirs = dirs;
        errs.join("; ")
    }
}

fn do_job(t: &Tracker, ns: &str, r: &str, abs: &Path, root: &Path, job: Job) -> Outcome {
    let mut o = Outcome::default();
    let id = |c: &str, rest: &str| format!("{ns}::{c}:{r}{rest}");
    match job {
        Job::Clone(url) => {
            let is_repo = abs.exists() && run(t, abs, &["rev-parse", "--git-dir"]).is_ok() && run(t, abs, &["rev-parse", "--show-prefix"]).map(|p| p.is_empty() || text(p).is_empty()).unwrap_or(false);
            if !is_repo {
                let dest = abs.to_string_lossy().into_owned();
                let (ok, _, said) = run3(t, root, &["clone", "--", &url, &dest]);
                if !ok { o.clone_error = Some(said); } else { o.clone_error = Some(String::new()); }
            }
        }
        Job::RefSet(name, target) => {
            let eid = id("Ref", &format!(":{name}"));
            let res = (|| -> Result<(), String> {
                if !is_sha(&target) { return Err(format!("{target:?} is not a commit id")); }
                let new = text(run(t, abs, &["rev-parse", "--verify", &format!("{target}^{{commit}}")])?);
                let full = format!("refs/{name}");
                match run(t, abs, &["rev-parse", "--verify", "-q", &full]) {
                    Err(_) => { run(t, abs, &["update-ref", &full, &new, ""])?; Ok(()) }
                    Ok(old) => {
                        let old = text(old);
                        if old == new { return Ok(()); }
                        if name.starts_with("tags/") { return Err("a tag is not moved (delete it and make it again)".into()); }
                        // the branch HEAD is on moves with its working tree (`reset --keep`: git refuses a move that would overwrite a local change); any other branch moves to any commit
                        if run(t, abs, &["symbolic-ref", "-q", "HEAD"]).map(text).ok().as_deref() == Some(full.as_str()) { run(t, abs, &["reset", "--keep", &new])?; return Ok(()); }
                        run(t, abs, &["update-ref", &full, &new, &old])?; Ok(())
                    }
                }
            })();
            o.receipts.push((eid, vec![("error".into(), json!(res.err().unwrap_or_default()))]));
        }
        Job::RefDel(name) => {
            let eid = id("Ref", &format!(":{name}"));
            let full = format!("refs/{name}");
            let res = (|| -> Result<(), String> {
                if run(t, abs, &["symbolic-ref", "-q", "HEAD"]).map(text).ok().as_deref() == Some(full.as_str()) { return Err("HEAD is on this branch: it is not deleted".into()); }
                run(t, abs, &["update-ref", "-d", &full])?; Ok(())
            })();
            match res { Ok(()) => o.drop.push(eid), Err(e) => o.receipts.push((eid, vec![("error".into(), json!(e))])) }
        }
        Job::Stage(paths) => {
            let eid = id("Work", "");
            let mut args = vec!["add", "-A", "--"]; args.extend(paths.iter().map(String::as_str));
            let res = run(t, abs, &args);
            let mut p: Props = vec![("error".into(), json!(res.as_ref().err().cloned().unwrap_or_default()))];
            if res.is_ok() { p.push(("stage".into(), json!(paths))); }
            o.receipts.push((eid, p));
        }
        Job::Commit(msg) => {
            let eid = id("Work", "");
            match run(t, abs, &["commit", "-q", "-m", &msg]) {
                Ok(_) => {
                    let sha = run(t, abs, &["rev-parse", "HEAD"]).map(text).unwrap_or_default();
                    o.receipts.push((eid, vec![("commit".into(), json!(msg)), ("made".into(), json!(id("Commit", &format!(":{sha}")))), ("error".into(), json!(""))]));
                    o.ask.push(format!("Commit:{sha}"));
                }
                Err(e) => o.receipts.push((eid, vec![("error".into(), json!(e))])),
            }
        }
        Job::Push { remote, name, force } => {
            let eid = id("Remote", &format!(":{remote}"));
            let spec = format!("refs/{name}:refs/{name}");
            let mut args = vec!["push"]; if force { args.push("--force"); } args.extend(["--", &remote, &spec]);
            let (ok, _, said) = run3(t, abs, &args);
            o.receipts.push((eid, vec![("pushed".into(), json!({"ref": id("Ref", &format!(":{name}")), "ok": ok, "message": said}))]));
        }
        Job::Fetch(remote) => {
            let eid = id("Remote", &format!(":{remote}"));
            let (ok, _, said) = run3(t, abs, &["fetch", "--", &remote]);
            o.receipts.push((eid, vec![("fetched".into(), json!({"ok": ok, "message": said}))]));
        }
        Job::RemoteUrl(name, url) => {
            let eid = id("Remote", &format!(":{name}"));
            let res = if run(t, abs, &["remote", "get-url", &name]).is_ok() { run(t, abs, &["remote", "set-url", &name, &url]) } else { run(t, abs, &["remote", "add", &name, &url]) };
            o.receipts.push((eid, vec![("error".into(), json!(res.err().unwrap_or_default()))]));
        }
    }
    o
}

/// Reads a repository: its props, its refs, the tips, the working tree, the remotes, and what the seat asked for.
fn refresh(t: &Tracker, ns: &str, r: &str, abs: &Path, asked: &BTreeMap<String, Props>, cache: &Cache) -> Result<(Props, Nodes), String> {
    if !abs.is_dir() { return Err(format!("{} is not a folder", abs.display())); }
    let bare = text(run(t, abs, &["rev-parse", "--is-bare-repository"]).map_err(|_| "not a git repository".to_string())?) == "true";
    if !bare && !text(run(t, abs, &["rev-parse", "--show-prefix"]).map_err(|_| "not a git repository".to_string())?).is_empty() { return Err("not a git repository (it is a folder inside one)".into()); }
    let id = |c: &str, rest: &str| format!("{ns}::{c}:{r}:{rest}");
    let mut extra: Props = vec![("bare".into(), json!(bare))];
    let remotes: Vec<(String, String)> = text(run(t, abs, &["config", "--get-regexp", r"^remote\..*\.url$"]).unwrap_or_default()).lines().filter_map(|l| {
        let (k, v) = l.split_once(' ')?;
        Some((k.strip_prefix("remote.")?.strip_suffix(".url")?.to_string(), v.to_string()))
    }).collect();
    if let Some((_, u)) = remotes.iter().find(|(n, _)| n == "origin").or(remotes.first()) { extra.push(("url".into(), json!(u))); }
    let mut nodes: Nodes = vec![];
    let mut tips: BTreeSet<String> = BTreeSet::new();
    if let Ok(head) = run(t, abs, &["symbolic-ref", "-q", "HEAD"]) {
        extra.push(("head".into(), json!(id("Ref", text(head).strip_prefix("refs/").unwrap_or("")))));
    } else if let Ok(h) = run(t, abs, &["rev-parse", "HEAD"]) { extra.push(("head".into(), json!(id("Commit", &text(h))))); }
    if let Ok(h) = run(t, abs, &["rev-parse", "-q", "--verify", "HEAD"]) { tips.insert(text(h)); }
    let refs = text(run(t, abs, &["for-each-ref", "--format=%(refname)%00%(objectname)%00%(*objectname)"]).unwrap_or_default());
    for l in refs.lines() {
        let f: Vec<&str> = l.split('\0').collect();
        if f.len() < 3 { continue; }
        let Some(name) = f[0].strip_prefix("refs/") else { continue };
        let kind = if name.starts_with("heads/") { "branch" } else if name.starts_with("tags/") { "tag" } else if name.starts_with("remotes/") { "remote" } else { continue };
        let sha = if f[2].is_empty() { f[1] } else { f[2] };
        if kind == "branch" { tips.insert(sha.to_string()); }
        nodes.push((id("Ref", name), vec![("kind".into(), json!(kind)), ("target".into(), json!(id("Commit", sha))), ("error".into(), json!(""))]));
    }
    for (n, u) in &remotes { nodes.push((id("Remote", n), vec![("url".into(), json!(u))])); }
    if !bare {
        let st = run(t, abs, &["status", "--porcelain=v1", "-z", "--untracked-files=all"]).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let (mut changes, mut staged) = (vec![], vec![]);
        let mut it = st.split('\0').filter(|s| !s.is_empty());
        while let Some(e) = it.next() {
            if e.len() < 4 { continue; }
            let (x, y, path) = (e.as_bytes()[0] as char, e.as_bytes()[1] as char, &e[3..]);
            if x == 'R' || x == 'C' { it.next(); }
            let name = |c: char| match c { 'M' | 'T' => "modified", 'A' => "added", 'D' => "deleted", 'R' => "renamed", 'C' => "copied", 'U' => "conflict", _ => "modified" };
            let state = if x == '?' { "untracked" } else if x == 'U' || y == 'U' { "conflict" } else if y != ' ' { name(y) } else { name(x) };
            if x != ' ' && x != '?' { staged.push(json!(path)); }
            changes.push(json!({"path": path, "state": state}));
        }
        nodes.push((format!("{ns}::Work:{r}"), vec![("changes".into(), J::Array(changes)), ("staged".into(), J::Array(staged))]));
    }
    // the objects: tips and what was asked
    let mut want: Vec<(String, String)> = tips.into_iter().map(|s| ("Commit".to_string(), s)).collect();
    for k in asked.keys() { if let Some((c, rest)) = k.split_once(':') { want.push((c.to_string(), rest.to_string())); } }
    let mut seen: HashSet<String> = HashSet::new();
    let mut i = 0;
    while i < want.len() {
        let (class, rest) = want[i].clone(); i += 1;
        if !seen.insert(format!("{class}:{rest}")) { continue; }
        let eid = id(&class, &rest);
        let key = format!("{class}:{rest}");
        let cached = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
        let props = match (class.as_str(), cached) {
            (_, Some(p)) => p,
            ("Commit", _) => { let p = commit(t, ns, r, abs, &rest); if let Ok(p) = &p { cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, p.clone()); } p.unwrap_or_else(|e| vec![("error".into(), json!(e))]) }
            ("Tree", _) => { let p = tree(t, ns, r, abs, &rest); if let Ok(p) = &p { cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, p.clone()); } p.unwrap_or_else(|e| vec![("error".into(), json!(e))]) }
            ("Blob", _) => { let p = blob(t, abs, &rest); if let Ok(p) = &p { cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, p.clone()); } p.unwrap_or_else(|e| vec![("error".into(), json!(e))]) }
            ("At", _) => match at(t, abs, &rest) {
                Ok(sha) => { want.push(("Commit".into(), sha.clone())); let tr = text(run(t, abs, &["rev-parse", &format!("{sha}^{{tree}}")]).unwrap_or_default()); vec![("when".into(), json!(rest)), ("commit".into(), json!(id("Commit", &sha))), ("tree".into(), json!(id("Tree", &tr))), ("error".into(), json!(""))] }
                Err(e) => vec![("when".into(), json!(rest)), ("error".into(), json!(e))],
            },
            ("History", _) => history(t, ns, r, abs, &rest, asked.get(&key).map(|p| p.as_slice()).unwrap_or(&[])),
            ("Change", _) => change(t, abs, &rest, cache),
            _ => continue,
        };
        nodes.push((eid, props));
    }
    Ok((extra, nodes))
}

fn commit(t: &Tracker, ns: &str, r: &str, abs: &Path, sha: &str) -> Result<Props, String> {
    let o = run(t, abs, &["log", "-1", "--no-show-signature", "--format=%an <%ae>%x00%ct%x00%P%x00%T%x00%B", sha])?;
    let s = String::from_utf8_lossy(&o).into_owned();
    let f: Vec<&str> = s.splitn(5, '\0').collect();
    if f.len() < 5 { return Err(format!("{sha} is not a commit")); }
    Ok(vec![
        ("message".into(), json!(f[4].trim_end_matches('\n'))),
        ("author".into(), json!(f[0])),
        ("time".into(), json!(f[1].parse::<i64>().unwrap_or(0))),
        ("parents".into(), J::Array(f[2].split_whitespace().map(|p| json!(format!("{ns}::Commit:{r}:{p}"))).collect())),
        ("tree".into(), json!(format!("{ns}::Tree:{r}:{}", f[3]))),
    ])
}
fn tree(t: &Tracker, ns: &str, r: &str, abs: &Path, sha: &str) -> Result<Props, String> {
    let o = run(t, abs, &["ls-tree", "-z", sha])?;
    let s = String::from_utf8_lossy(&o).into_owned();
    let entries: Vec<J> = s.split('\0').filter(|e| !e.is_empty()).filter_map(|e| {
        let (meta, name) = e.split_once('\t')?;
        let m: Vec<&str> = meta.split(' ').collect();
        let class = match m.get(1).copied()? { "tree" => "Tree", "commit" => "Commit", _ => "Blob" };
        Some(json!({"name": name, "mode": m[0], "id": format!("{ns}::{class}:{r}:{}", m.get(2)?)}))
    }).collect();
    Ok(vec![("entries".into(), J::Array(entries))])
}
fn blob(t: &Tracker, abs: &Path, sha: &str) -> Result<Props, String> {
    let b = run(t, abs, &["cat-file", "blob", sha])?;
    let size = b.len();
    match String::from_utf8(b) {
        Ok(s) if !s.contains('\0') => Ok(vec![("text".into(), json!(s)), ("size".into(), json!(size)), ("binary".into(), json!(false))]),
        _ => Ok(vec![("size".into(), json!(size)), ("binary".into(), json!(true))]),
    }
}
/// The commit HEAD's history had at `when`: a sha or a ref name, else a time.
fn at(t: &Tracker, abs: &Path, when: &str) -> Result<String, String> {
    if let Ok(o) = run(t, abs, &["rev-parse", "--verify", "-q", &format!("{when}^{{commit}}")]) { return Ok(text(o)); }
    let o = run(t, abs, &["rev-list", "-1", &format!("--before={when}"), "HEAD"])?;
    let s = text(o);
    if s.is_empty() { Err(format!("no commit at {when}")) } else { Ok(s) }
}
fn history(t: &Tracker, ns: &str, r: &str, abs: &Path, path: &str, bounds: &[(String, J)]) -> Props {
    let mut props: Props = vec![];
    let mut args: Vec<String> = vec!["log".into(), "--format=%H".into()];
    for (k, v) in bounds { if let Some(s) = v.as_str() { props.push((k.clone(), json!(s))); args.push(format!("--{}={s}", if k == "from" { "since" } else { "until" })); } }
    args.extend(["HEAD".into(), "--".into(), path.into()]);
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(t, abs, &a) {
        Ok(o) => { props.push(("commits".into(), J::Array(text(o).lines().map(|s| json!(format!("{ns}::Commit:{r}:{s}"))).collect()))); props.push(("error".into(), json!(""))); }
        Err(e) => props.push(("error".into(), json!(e))),
    }
    props
}
fn change(t: &Tracker, abs: &Path, key: &str, cache: &Cache) -> Props {
    let err = |e: String| vec![("error".into(), json!(e))];
    let Some((from, to)) = key.split_once(':') else { return err("a change is <from>:<to>".into()) };
    let resolve = |x: &str| run(t, abs, &["rev-parse", "--verify", &format!("{x}^{{commit}}")]).map(text);
    let (a, b) = match (resolve(from), resolve(to)) { (Ok(a), Ok(b)) => (a, b), (Err(e), _) | (_, Err(e)) => return err(e) };
    let ck = format!("change:{a}:{b}");
    if let Some(p) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&ck) { return p.clone(); }
    let o = match run(t, abs, &["diff", "--name-status", "-z", "--no-renames", &a, &b]) { Ok(o) => o, Err(e) => return err(e) };
    let s = String::from_utf8_lossy(&o).into_owned();
    let toks: Vec<&str> = s.split('\0').filter(|x| !x.is_empty()).collect();
    let (mut files, mut diff) = (vec![], vec![]);
    for c in toks.chunks(2) {
        let [st, path] = c else { continue };
        let state = match st.chars().next() { Some('A') => "added", Some('D') => "deleted", _ => "modified" };
        files.push(json!({"path": path, "state": state}));
        let side = |rev: &str| run(t, abs, &["cat-file", "blob", &format!("{rev}:{path}")]).ok();
        let (old, new) = (if state == "added" { Some(vec![]) } else { side(&a) }, if state == "deleted" { Some(vec![]) } else { side(&b) });
        let text_of = |x: Option<Vec<u8>>| x.and_then(|b| if b.contains(&0) { None } else { String::from_utf8(b).ok() });
        match (text_of(old), text_of(new)) {
            (Some(x), Some(y)) => diff.push(json!({"path": path, "binary": false, "hunks": crate::bridge::hunks(&x, &y)})),
            _ => diff.push(json!({"path": path, "binary": true, "hunks": []})),
        }
    }
    let p: Props = vec![("files".into(), J::Array(files)), ("diff".into(), J::Array(diff)), ("error".into(), json!(""))];
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(ck, p.clone());
    p
}

/// The props a seat writes on a class (what the peer's meta lists as its setters).
pub fn setters(class: &str) -> Option<&'static [&'static str]> {
    match class { "Repo" => Some(&["path", "url"]), "Ref" => Some(&["target"]), "Work" => Some(&["stage", "commit"]), "Remote" => Some(&["url", "push", "fetch"]), "History" => Some(&["from", "to"]), _ => None }
}
