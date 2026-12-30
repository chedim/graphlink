//! Glob and Search as entities of the fs peer (docs/fs-search.md): made by writing their props, answered on a thread, made again when the disk changes (the watcher's events).
//! No limit of our own: every path and every match is kept, a file of any size is read whole.
use crate::watch::Watch;
use ignore::WalkBuilder;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

pub type Props = Vec<(String, J)>;

pub const CLASSES: [&str; 2] = ["Glob", "Search"];

/// The props a seat writes on a class (what the peer's meta lists as its setters).
pub fn setters(class: &str) -> Option<&'static [&'static str]> {
    match class { "Glob" => Some(&["pattern"]), "Search" => Some(&["pattern", "in", "ignore_case", "context", "ignored"]), _ => None }
}

struct Q {
    class: &'static str,
    props: BTreeMap<String, J>,
    dirty: bool,
    running: bool,
    gen: u64,
    result: Option<Props>,
}

pub struct Queries {
    ns: String,
    root: PathBuf,
    canon: PathBuf,
    items: BTreeMap<String, Q>,
    tx: Sender<(String, u64, Props)>,
    rx: Receiver<(String, u64, Props)>,
}

impl Queries {
    pub fn new(ns: &str, root: PathBuf) -> Queries {
        let (tx, rx) = channel();
        Queries { ns: ns.to_string(), canon: root.canonicalize().unwrap_or_else(|_| root.clone()), root, items: BTreeMap::new(), tx, rx }
    }

    /// `(class, key)` when `id` is a Glob or a Search of this peer.
    pub fn parse(&self, id: &str) -> Option<(&'static str, String)> {
        let rest = id.strip_prefix(&format!("{}::", self.ns))?;
        let (class, key) = rest.split_once(':')?;
        CLASSES.iter().find(|c| **c == class).filter(|_| !key.is_empty()).map(|c| (*c, key.to_string()))
    }

    /// A write: `None` accepted, `Some(why)` refused.
    pub fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let (class, key) = self.parse(id)?.clone().into();
        let k = format!("{class}:{key}");
        if prop.is_empty() && value.is_null() { self.items.remove(&k); return None; }
        let allowed = setters(class).unwrap();
        let writes: Vec<(String, J)> = if prop.is_empty() { value.get("props").and_then(J::as_object).map(|o| o.iter().map(|(a, b)| (a.clone(), b.clone())).collect()).unwrap_or_default() } else { vec![(prop.to_string(), value.clone())] };
        for (n, v) in &writes {
            if !allowed.contains(&n.as_str()) { return Some(format!("{id}.{n} is not writable: only {} are", allowed.join(", "))); }
            let ok = match n.as_str() { "pattern" | "in" => v.is_string(), "ignore_case" | "ignored" => v.is_boolean(), "context" => v.as_u64().is_some(), _ => true };
            if !ok { return Some(format!("{id}.{n} has the wrong type")); }
        }
        let q = self.items.entry(k).or_insert(Q { class, props: BTreeMap::new(), dirty: true, running: false, gen: 0, result: None });
        for (n, v) in writes { q.props.insert(n, v); }
        q.dirty = true; q.gen += 1;
        None
    }

    pub fn nodes(&mut self, watch: &mut Watch, events: &[PathBuf]) -> Vec<(String, Props)> {
        let git = self.canon.join(".git");
        if events.iter().any(|e| e.starts_with(&self.canon) && !e.starts_with(&git)) { for q in self.items.values_mut() { q.dirty = true; } }
        while let Ok((k, gen, p)) = self.rx.try_recv() {
            if let Some(q) = self.items.get_mut(&k) { q.running = false; if gen == q.gen { q.result = Some(p); } else { q.dirty = true; } }
        }
        let watched = if self.items.is_empty() { Ok(()) } else { watch.ensure(&self.canon, true) };
        for (k, q) in self.items.iter_mut() {
            if q.dirty && !q.running {
                q.dirty = false; q.running = true;
                let (tx, k, root, class, props, gen) = (self.tx.clone(), k.clone(), self.root.clone(), q.class, q.props.clone(), q.gen);
                std::thread::spawn(move || { let p = compute(&root, class, &props); let _ = tx.send((k, gen, p)); });
            }
        }
        self.items.iter().filter_map(|(k, q)| {
            let mut p = q.result.clone()?;
            if let Err(why) = &watched { if let Some(e) = p.iter_mut().find(|(n, v)| n == "error" && v.as_str() == Some("")) { e.1 = json!(why); } }
            Some((format!("{}::{}", self.ns, k), p))
        }).collect()
    }
}

fn walk(root: &Path, ignored: bool, hidden: bool) -> Vec<(String, PathBuf)> {
    let mut b = WalkBuilder::new(root);
    b.require_git(false).hidden(!hidden).sort_by_file_path(|a, b| a.cmp(b));
    if ignored { b.ignore(false).git_ignore(false).git_global(false).git_exclude(false).parents(false); }
    b.filter_entry(|e| e.file_name() != ".git");
    let mut out = vec![];
    for e in b.build().flatten() {
        if !e.file_type().map_or(false, |t| t.is_file()) { continue; }
        let Ok(rel) = e.path().strip_prefix(root) else { continue };
        out.push((rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"), e.path().to_path_buf()));
    }
    out
}

fn glob(pattern: &str) -> Result<globset::GlobMatcher, String> {
    globset::GlobBuilder::new(pattern).literal_separator(true).build().map(|g| g.compile_matcher()).map_err(|e| format!("{pattern:?} is not a glob: {e}"))
}

fn compute(root: &Path, class: &str, props: &BTreeMap<String, J>) -> Props {
    let s = |k: &str| props.get(k).and_then(J::as_str).map(String::from);
    let flag = |k: &str| props.get(k) == Some(&json!(true));
    let Some(pattern) = s("pattern") else { return failed(class, "write the pattern".into()) };
    if class == "Glob" {
        let m = match glob(&pattern) { Ok(m) => m, Err(e) => return failed(class, e) };
        let paths: Vec<J> = walk(root, true, true).into_iter().filter(|(rel, _)| m.is_match(rel)).map(|(rel, _)| json!(format!("fs::File:{rel}"))).collect();
        return vec![("paths".into(), J::Array(paths)), ("error".into(), json!(""))];
    }
    let re = match regex::RegexBuilder::new(&pattern).case_insensitive(flag("ignore_case")).build() { Ok(r) => r, Err(e) => return failed(class, format!("{pattern:?} is not a regex: {e}")) };
    let context = props.get("context").and_then(J::as_u64).unwrap_or(0) as usize;
    enum Scope { All, Folder(String), Glob(globset::GlobMatcher) }
    let scope = match s("in").filter(|x| !x.is_empty()) {
        None => Scope::All,
        Some(i) if root.join(&i).is_dir() => Scope::Folder(i.trim_matches('/').to_string()),
        Some(i) => match glob(&i) { Ok(m) => Scope::Glob(m), Err(e) => return failed(class, e) },
    };
    let (mut matches, mut skipped) = (vec![], 0u64);
    for (rel, abs) in walk(root, flag("ignored"), false) {
        let inside = match &scope { Scope::All => true, Scope::Folder(f) => f.is_empty() || f == "." || rel.starts_with(&format!("{f}/")), Scope::Glob(m) => m.is_match(&rel) };
        if !inside { continue; }
        let Ok(bytes) = std::fs::read(&abs) else { continue };
        let Ok(text) = String::from_utf8(bytes).map_err(|_| ()).and_then(|t| if t.contains('\0') { Err(()) } else { Ok(t) }) else { skipped += 1; continue };
        let lines: Vec<&str> = text.split('\n').collect();
        let n = if text.ends_with('\n') { lines.len() - 1 } else { lines.len() };
        for i in 0..n {
            if !re.is_match(lines[i]) { continue; }
            let line = |x: &str| json!(x.strip_suffix('\r').unwrap_or(x));
            matches.push(json!({"path": rel, "line": i + 1, "text": line(lines[i]),
                "before": lines[i.saturating_sub(context)..i].iter().map(|x| line(x)).collect::<Vec<_>>(),
                "after": lines[(i + 1).min(n)..(i + 1 + context).min(n)].iter().map(|x| line(x)).collect::<Vec<_>>()}));
        }
    }
    vec![("count".into(), json!(matches.len())), ("matches".into(), J::Array(matches)), ("skipped".into(), json!(skipped)), ("error".into(), json!(""))]
}

fn failed(class: &str, why: String) -> Props {
    if class == "Glob" { vec![("paths".into(), json!([])), ("error".into(), json!(why))] } else { vec![("count".into(), json!(0)), ("matches".into(), json!([])), ("skipped".into(), json!(0)), ("error".into(), json!(why))] }
}
