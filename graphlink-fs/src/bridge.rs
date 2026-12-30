//! The turn of the bridge: the seat's edits of the graph are applied to the disk, then every attached file is read and what changed is published.
use crate::git::Git;
use crate::peer::Peer;
use graphlink_core::draft::Drafts;
use graphlink_core::batch;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use crate::watch::Watch;

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    root: PathBuf,
    /// the attached files (the entities of the graph): path relative to the root
    files: BTreeMap<String, ()>,
    /// the append acts made (`<path>:append:<n>` -> what they say about themselves): an act is delivered once
    acts: BTreeMap<String, (bool, String)>,
    seen: HashMap<String, Vec<(String, J)>>,
    /// the diffs (`Diff:<key>` -> its `left` and `right` file ids)
    diffs: BTreeMap<String, (String, String)>,
    git: Git,
    queries: crate::search::Queries,
    /// the edit and read acts (`<path>:edit:<n>`, `<path>:read:<n>`) -> what they say about themselves
    acts2: BTreeMap<String, Vec<(String, J)>>,
    /// what a file read as, by path, with the size and mtime it had: a file whose size and mtime did not move is not read again (a large file is read once per change)
    read: HashMap<String, (Option<(u64, std::time::SystemTime)>, Vec<(String, J)>)>,
    /// the disk, watched: a file is read when the watcher said it changed (or the peer wrote it), and not before
    watch: Watch,
    canon: PathBuf,
    /// the files as the watcher spells their paths
    cpaths: HashMap<String, PathBuf>,
    changed: HashSet<String>,
    /// the edit and read acts the seat is making prop by prop (its door writes `old`, then `new`, ...): done when a turn passes with no write to them
    drafts: Drafts,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, root: PathBuf) -> Bridge { let canon = root.canonicalize().unwrap_or_else(|_| root.clone()); Bridge { canon,  peer, ns: ns.to_string(), git: Git::new(ns, root.clone()), queries: crate::search::Queries::new(ns, root.clone()), root, files: BTreeMap::new(), acts: BTreeMap::new(), diffs: BTreeMap::new(), acts2: BTreeMap::new(), seen: HashMap::new(), read: HashMap::new(), watch: Watch::new(), cpaths: HashMap::new(), changed: HashSet::new(), drafts: Drafts::new() } }

    /// How many times the peer ran git (tests read it: a quiet repository is not read).
    pub fn git_runs(&self) -> usize { self.git.runs() }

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
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-fs: {e}"); }
        Ok(())
    }

    /// Nothing is "already made" for the batch: a File written to disk, a diff or a git change cannot be taken back, so a refused batch takes back only the drafts of acts.
    fn made(&self, _id: &str) -> bool { false }

    /// A refused batch takes back the act it began (its draft: it is not done).
    fn discard(&mut self, id: &str) { self.drafts.forget(id); }

    /// The path an id names under the root, or why it is refused (`..`, an absolute path, an empty one).
    fn path_of(&self, id: &str) -> Result<(String, PathBuf), String> {
        let rel = id.strip_prefix(&format!("{}::File:", self.ns)).filter(|r| !r.is_empty()).ok_or_else(|| format!("{id}: only {}::File:<path> can be edited", self.ns))?;
        let p = Path::new(rel);
        if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) { return Err(format!("refused: {rel} is outside the root (a path is relative to it, with no ..)")); }
        Ok((rel.to_string(), self.root.join(p)))
    }

    /// One edit of the graph, made true on the disk. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let ns = format!("{}::File:", self.ns);
        if let Some(r) = id.strip_prefix(&ns) { for k in self.files.keys() { if r == k || r.starts_with(&format!("{k}:")) { self.changed.insert(k.clone()); } } }
        self.apply_one(id, prop, value)
    }

    fn apply_one(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        if self.git.parse(id).is_some() { return self.git.apply(id, prop, value); }
        if self.queries.parse(id).is_some() { return self.queries.apply(id, prop, value); }
        if let Some((kind, rel, n)) = self.act2_of(id) { return self.act2(kind, rel, n, prop, value); }
        if let Some((rel, n)) = id.strip_prefix(&format!("{}::File:", self.ns)).and_then(|r| r.split_once(":append:")) { return self.act(rel, n, prop, value); }
        if let Some(key) = id.strip_prefix(&format!("{}::Diff:", self.ns)) { return self.diff_edit(key, prop, value); }
        let (rel, path) = match self.path_of(id) { Ok(x) => x, Err(why) => return Some(why) };
        let write = |path: &Path, text: &str| -> Result<(), String> {
            if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| format!("refused: {e}"))?; }
            std::fs::write(path, text).map_err(|e| format!("refused: {rel}: {e}"))
        };
        match (prop, value) {
            // the entity is removed from the graph: the file goes with it
            ("", J::Null) => { self.files.remove(&rel); self.acts.retain(|k, _| !k.starts_with(&format!("{rel}:append:"))); match std::fs::remove_file(&path) { Ok(()) => None, Err(e) if e.kind() == std::io::ErrorKind::NotFound => None, Err(e) => Some(format!("refused: {rel}: {e}")) } }
            // the entity is created: the file is attached, and made when the entity brings its content
            ("", v) => {
                if let Some(text) = v.get("props").and_then(|p| p.get("content")).and_then(J::as_str) { if let Err(why) = write(&path, text) { return Some(why); } }
                self.files.insert(rel, ()); None
            }
            ("content", J::String(text)) => match write(&path, text) { Ok(()) => { self.files.insert(rel, ()); None } Err(why) => Some(why) },
            ("content", _) => Some(format!("refused: {rel}.content is text")),
            _ => Some(format!("{id}.{prop} is not writable: only `content` is, and removing the entity removes the file")),
        }
    }

    /// `(kind, path, n)` when `id` is an edit or a read act of a file.
    fn act2_of<'a>(&self, id: &'a str) -> Option<(&'static str, &'a str, &'a str)> {
        let r = id.strip_prefix(&format!("{}::File:", self.ns))?;
        ["edit", "read"].into_iter().find_map(|kind| r.split_once(&format!(":{kind}:")).map(|(rel, n)| (kind, rel, n)))
    }

    /// The acts written prop by prop in an earlier turn and not since are done now, once, with what was written.
    fn make_drafts(&mut self) {
        for (id, props) in self.drafts.ready() {
            let Some((kind, rel, n)) = self.act2_of(&id).map(|(k, r, n)| (k, r.to_string(), n.to_string())) else { continue };
            self.act2(kind, &rel, &n, "", &json!({"props": props}));
        }
    }

    /// An edit of `Diff:<key>`: `left` and `right` name two files of this peer (they are attached); deleting the entity forgets the diff and leaves the files.
    fn diff_edit(&mut self, key: &str, prop: &str, value: &J) -> Option<String> {
        let set = |this: &mut Bridge, side: &str, v: &J| -> Option<String> {
            let Some(id) = v.as_str() else { return Some(format!("refused: {side} is the id of a file entity")) };
            let rel = match this.path_of(id) { Ok((rel, _)) => rel, Err(why) => return Some(why) };
            this.files.insert(rel, ());
            let e = this.diffs.entry(key.to_string()).or_default();
            if side == "left" { e.0 = id.to_string() } else { e.1 = id.to_string() }
            None
        };
        match (prop, value) {
            ("", J::Null) => { self.diffs.remove(key); None }
            ("", v) => {
                self.diffs.entry(key.to_string()).or_default();
                for side in ["left", "right"] { if let Some(x) = v.get("props").and_then(|p| p.get(side)) { if let Some(why) = set(self, side, x) { return Some(why); } } }
                None
            }
            ("left", v) | ("right", v) => set(self, prop, v),
            _ => Some(format!("{}::Diff:{key}.{prop} is not writable: only `left` and `right` are", self.ns)),
        }
    }

    /// An append act: creating it adds its text to the end of the file; deleting it forgets it (the file keeps what it was given).
    fn act(&mut self, rel: &str, n: &str, prop: &str, value: &J) -> Option<String> {
        let key = format!("{rel}:append:{n}");
        let (_, path) = match self.path_of(&format!("{}::File:{rel}", self.ns)) { Ok(x) => x, Err(why) => return Some(why) };
        match (prop, value) {
            ("", J::Null) => { self.acts.remove(&key); None }
            ("", _) | ("text", _) => {
                if self.acts.contains_key(&key) { return None; }
                // created with its props, or by writing its `text` (the first write makes the act)
                let text = if prop == "text" { value.as_str() } else { value.get("props").and_then(|p| p.get("text")).and_then(J::as_str) };
                let Some(text) = text else { return Some(format!("refused: an append needs its `text`")) };
                use std::io::Write;
                let done = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(&path)).and_then(|mut f| f.write_all(text.as_bytes()));
                self.files.insert(rel.to_string(), ());
                self.acts.insert(key, match done { Ok(()) => (true, "ok".to_string()), Err(e) => (false, e.to_string()) });
                None
            }
            _ => Some(format!("{}::File:{key}.{prop} is not writable: an append is created once", self.ns)),
        }
    }

    /// An `edit` or a `read` act of a file: created with its props, it does its work once and says the outcome on itself; deleting it forgets it.
    fn act2(&mut self, kind: &str, rel: &str, n: &str, prop: &str, value: &J) -> Option<String> {
        let key = format!("{rel}:{kind}:{n}");
        let (_, path) = match self.path_of(&format!("{}::File:{rel}", self.ns)) { Ok(x) => x, Err(why) => return Some(why) };
        let id = format!("{}::File:{key}", self.ns);
        if prop.is_empty() && value.is_null() { self.acts2.remove(&key); self.drafts.forget(&id); return None; }
        // written prop by prop (the seat's door makes an entity so): kept, the act is done when the writes are over
        if !prop.is_empty() && !self.acts2.contains_key(&key) && (if kind == "edit" { &["old", "new", "all"][..] } else { &["from", "to"][..] }).contains(&prop) { self.drafts.write(&id, prop, value); return None; }
        if !prop.is_empty() { return Some(format!("{}::File:{key}.{prop} is not writable: an act is created once, with its props", self.ns)); }
        if self.acts2.contains_key(&key) { return None; }
        let props = value.get("props").cloned().unwrap_or(json!({}));
        let fail = |why: String| vec![("ok".to_string(), json!(false)), ("result".to_string(), json!(why))];
        let outcome: Vec<(String, J)> = match std::fs::read(&path).map(String::from_utf8) {
            Err(e) => fail(format!("{rel}: {e}")),
            Ok(Err(_)) => fail(format!("{rel} is not text")),
            Ok(Ok(content)) if kind == "read" => {
                let lines: Vec<&str> = content.split_inclusive('\n').collect();
                let num = |k: &str| props.get(k).and_then(J::as_u64).map(|x| x as usize);
                let (from, to) = (num("from").unwrap_or(1).max(1), num("to").unwrap_or(lines.len()));
                let window: String = if from > to { String::new() } else { lines.iter().skip(from - 1).take(to + 1 - from).copied().collect() };
                vec![("ok".into(), json!(true)), ("text".into(), json!(window)), ("lines".into(), json!(lines.len()))]
            }
            Ok(Ok(content)) => {
                let (old, new) = (props.get("old").and_then(J::as_str), props.get("new").and_then(J::as_str));
                let all = props.get("all") == Some(&json!(true));
                match (old, new) {
                    (Some(old), Some(new)) => {
                        let found = if old.is_empty() { 0 } else { content.matches(old).count() };
                        if old.is_empty() { fail("old is empty: name the text to replace".into()) }
                        else if old == new { fail("old and new are the same: nothing to change".into()) }
                        else if found == 0 { fail(format!("old is not in {rel}")) }
                        else if found > 1 && !all { fail(format!("old is in {rel} {found} times: make it longer to name one place, or write all: true")) }
                        else {
                            match std::fs::write(&path, content.replace(old, new)) {
                                Ok(()) => { self.files.insert(rel.to_string(), ()); vec![("ok".into(), json!(true)), ("result".into(), json!("ok")), ("replacements".into(), json!(found))] }
                                Err(e) => fail(format!("{rel}: {e}")),
                            }
                        }
                    }
                    _ => fail("an edit needs `old` and `new` (text)".into()),
                }
            }
        };
        self.acts2.insert(key, outcome);
        None
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        let mut nodes: Vec<(String, Vec<(String, J)>)> = vec![];
        let events = self.watch.drain();
        let rels: Vec<String> = self.files.keys().cloned().collect();
        for rel in &rels {
            // the watcher spells a path as the disk does: the folder of the file, resolved
            if !self.cpaths.contains_key(rel) || self.changed.contains(rel) {
                let path = self.root.join(rel);
                let cp = match (path.parent().and_then(|p| p.canonicalize().ok()), path.file_name()) { (Some(p), Some(n)) => p.join(n), _ => self.canon.join(rel) };
                self.cpaths.insert(rel.clone(), cp);
            }
        }
        for ev in &events { for rel in &rels { if self.cpaths[rel].starts_with(ev) { self.changed.insert(rel.clone()); } } }
        for rel in &rels {
            let path = self.root.join(rel);
            let mut props: Vec<(String, J)> = vec![];
            let watched = match self.cpaths[rel].parent() { Some(dir) => self.watch.ensure(dir, false), None => Ok(()) };
            let again = self.changed.remove(rel) || !self.read.contains_key(rel);
            if !again { props = self.read[rel].1.clone(); } else { match std::fs::metadata(&path) {
                Ok(m) => {
                    let stamp = (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH));
                    if let Some((_, p)) = self.read.get(rel).filter(|(was, _)| *was == Some(stamp)) { props = p.clone(); } else {
                        props.push(("exists".into(), json!(true)));
                        props.push(("size".into(), json!(m.len())));
                        let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                        props.push(("mtime".into(), json!(mtime)));
                        match std::fs::read(&path).map(String::from_utf8) { Ok(Ok(text)) => props.push(("content".into(), json!(text))), Ok(Err(_)) => props.push(("error".into(), json!("not text"))), Err(e) => props.push(("error".into(), json!(e.to_string()))) }
                        self.read.insert(rel.clone(), (Some(stamp), props.clone()));
                    }
                }
                Err(_) => { props.push(("exists".into(), json!(false))); self.read.insert(rel.clone(), (None, props.clone())); }
            } }
            if let Err(why) = watched { if !props.iter().any(|(k, _)| k == "error") { props.push(("error".into(), json!(why))); } }
            nodes.push((format!("{}::File:{rel}", self.ns), props));
        }
        for (key, props) in &self.acts2 { nodes.push((format!("{}::File:{key}", self.ns), props.clone())); }
        nodes.extend(self.git.nodes(&mut self.watch, &events));
        nodes.extend(self.queries.nodes(&mut self.watch, &events));
        let mut diff_nodes: Vec<(String, Vec<(String, J)>)> = vec![];
        for (key, (ok, result)) in &self.acts {
            nodes.push((format!("{}::File:{key}", self.ns), vec![("result".into(), json!(result)), ("delivered".into(), json!(ok))]));
        }
        for (key, (l, r)) in &self.diffs {
            let text = |id: &str| -> Result<String, String> {
                let rel = id.strip_prefix(&format!("{}::File:", self.ns)).unwrap_or(id);
                let props = nodes.iter().find(|(n, _)| n == id).map(|(_, p)| p).ok_or_else(|| format!("{rel} is not named"))?;
                let get = |k: &str| props.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
                if get("exists") == Some(json!(false)) { return Err(format!("{rel} is absent")); }
                get("content").and_then(|v| v.as_str().map(String::from)).ok_or_else(|| format!("{rel} is not text"))
            };
            let props = if l.is_empty() || r.is_empty() { vec![("diff".into(), J::Null), ("error".into(), json!("left and right are not both written"))] } else {
                match (text(l), text(r)) {
                    (Ok(a), Ok(b)) => vec![("diff".into(), hunks(&a, &b)), ("error".into(), json!(""))],
                    (Err(e), _) | (_, Err(e)) => vec![("diff".into(), J::Null), ("error".into(), json!(e))],
                }
            };
            diff_nodes.push((format!("{}::Diff:{key}", self.ns), props));
        }
        nodes.extend(diff_nodes);
        nodes.push((format!("{}::About:main", self.ns), vec![("doc".into(), json!(ABOUT_DOC)), ("text".into(), json!(about_text(&self.ns)))]));
        for (eid, props) in &nodes {
            live.insert(eid.clone());
            let meta_id = meta_id(&self.ns, eid);
            live.insert(meta_id.clone());
            if self.seen.get(eid) != Some(props) {
                for (name, v) in props { if let Err(e) = self.peer.publish(eid, name, v) { eprintln!("graphlink-fs: cannot publish {eid}.{name} yet: {e}"); } }
                let class = if eid.ends_with("::About:main") { "About" } else if eid.contains("::Diff:") { "Diff" } else if eid.contains(":append:") { "Append" } else if eid.contains(":edit:") { "Edit" } else if eid.contains(":read:") && eid.contains("::File:") { "Read" } else { eid.strip_prefix(&format!("{}::", self.ns)).and_then(|r| r.split_once(':')).map(|(c, _)| c).filter(|c| crate::git::CLASSES.contains(c) || crate::search::CLASSES.contains(c)).unwrap_or("File") };
                let meta = json!({"class": class, "parents": [class], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": if class == "File" { json!([{"name": "content", "prop": "content"}]) } else if class == "Diff" { json!([{"name": "left", "prop": "left"}, {"name": "right", "prop": "right"}]) } else if let Some(names) = crate::git::setters(class).or_else(|| crate::search::setters(class)) { json!(names.iter().map(|n| json!({"name": n, "prop": n})).collect::<Vec<_>>()) } else { json!([]) }});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-fs: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid.clone(), props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-fs: cannot retire {gone}: {e}"); } }
    }
}

/// The hunks that turn `a` into `b`: `{left_line, right_line, removed, added}`, lines 1-based; none when they are the same.
pub fn hunks(a: &str, b: &str) -> J {
    use similar::{DiffTag, TextDiff};
    let (la, lb): (Vec<&str>, Vec<&str>) = (a.split_inclusive('\n').collect(), b.split_inclusive('\n').collect());
    let line = |s: &str| s.strip_suffix('\n').unwrap_or(s).to_string();
    let d = TextDiff::from_slices(&la, &lb);
    J::Array(d.ops().iter().filter(|o| o.tag() != DiffTag::Equal).map(|o| {
        let (or, nr) = (o.old_range(), o.new_range());
        json!({"left_line": or.start + 1, "right_line": nr.start + 1, "removed": la[or].iter().map(|s| line(s)).collect::<Vec<_>>(), "added": lb[nr].iter().map(|s| line(s)).collect::<Vec<_>>()})
    }).collect())
}

/// `<ns>::#meta:File:<path>` for `<ns>::File:<path>`: the names of a node as the seat reads them.
fn meta_id(ns: &str, eid: &str) -> String { format!("{ns}::#meta:{}", eid.strip_prefix(&format!("{ns}::")).unwrap_or(eid)) }

const ABOUT_DOC: &str = "the files under the seat's folder: read, write, edit, append, compare, and the git repositories in it";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    r#"This peer is a folder. Its entities are <ns>::Class:key; to make one, create it with its props; to change one, write a prop; to remove one, delete it.

FILES. <ns>::File:<path> is a file, <path> relative to the root (an absolute path or one with .. is refused). Create it with content to write the file, or without content to attach a file that exists; write content to replace it; delete the entity to delete the file. Read exists, size, mtime and content (error says "not text" for a file that is not text). Three acts, each made by creating <ns>::File:<path>:<act>:<n> (<n> is your own number; a repeated <n> does nothing) and each says its outcome on itself:
- append (<ns>::File:<path>:append:<n>), with text: adds the text to the end (the file is made when missing); says delivered and result.
- edit (<ns>::File:<path>:edit:<n>), with old, new and all (true or false): replaces old by new in the file. It is refused, and nothing is written, when old is empty, old is new, old is not in the file, or it is in the file more than once and all is not true. It says ok (true or false), result (ok, or the reason) and replacements (how many were made).
- read (<ns>::File:<path>:read:<n>), with from and to (1-based lines, to included, either may be left out): says text, just those lines, and lines, how many lines the file has. ok is false when the file is not text.

DIFF. Create <ns>::Diff:<key> and write left and right, the ids of two <ns>::File:<path> entities; read diff, a list of hunks {left_line, right_line, removed, added} (lines 1-based; removed and added are lists of lines; [] means the files are the same) and error (empty, or why there is no diff: a file is absent or not text). It follows the files as they change. Delete the entity to forget it.

FOLLOWING THE DISK. Files, diffs and git entities follow the disk by watching it (the host's native file watcher), not by polling: a change made on the disk by anything changes the entities, and a repository or file that nothing touches is not read. If the watcher cannot start or cannot watch a path, error says so on the entity (Repo, File).

GLOB AND SEARCH. Create <ns>::Glob:<key> with pattern (a glob relative to the root: **/*.rs, src/*.c1f) and read paths (the <ns>::File:<path> ids that match, sorted) and error. Create <ns>::Search:<key> (grep) with pattern (a regex, matched per line) and, if you want, in (a glob or a folder; default the whole root), ignore_case (true or false), context (lines around a match) and ignored (true: also search what .gitignore ignores; default false); read matches ([{path, line, text, before, after}], line 1-based), count, skipped (binary files not searched) and error. Both are made again when files appear, disappear or change. Delete the entity to forget it. They give no limit on matches or file size.

GIT. The repositories under the root, by the host's own git (its credentials; this peer holds no token). <r> is a name you choose for a repository (no colon).
- <ns>::Repo:<r>: create it with path (relative to the root) to open the repository there. If path holds no repository, state says absent and error says why; write url to clone it there (state is cloning, then ready; the peer goes on meanwhile). Read path, url, head (the id of the Ref HEAD is on), bare, state, error. Delete the entity to forget the repository (nothing on the disk is removed).
- <ns>::Ref:<r>:<name>: a branch, a tag or a remote branch; <name> is heads/<branch>, tags/<tag> or remotes/<remote>/<branch>. Read kind (branch, tag, remote) and target (a Commit id). Write target (a Commit id) to make a branch or tag or to move a branch to any commit (the branch HEAD is on moves with its working tree and git refuses a move that would overwrite a local change; error says why, nothing changes); a tag is not moved. Delete the entity to delete the ref (not the branch HEAD is on).
- <ns>::Work:<r>: the working tree. Read changes ([{path, state}]) and staged (paths). Write stage (a list of paths) to stage them, then commit (a message) to commit what is staged: made is the new Commit id, and error says why git refused (for example nothing is staged).
- <ns>::Commit:<r>:<sha>, <ns>::Tree:<r>:<sha>, <ns>::Blob:<r>:<sha>: the objects. The branch tips are shown; any other you read by creating it (a repository can be large, so nothing else is read until you ask); delete it to take it away. Commit has message, author, time (seconds), parents (Commit ids), tree (a Tree id). Tree has entries [{name, mode, id}] (ids of Trees and Blobs). Blob has text, size and binary (a binary blob has no text).
- Time: create <ns>::At:<r>:<when> (a sha, a ref name like HEAD~2 or heads/main, or a time like 2026-12-01T10:00:00Z) and read commit (the Commit HEAD had then), tree and error. Create <ns>::History:<r>:<path> and read commits (the Commit ids that touched the path, newest first); write from or to (times) to bound it. Create <ns>::Change:<r>:<from>:<to> (two commits or ref names) and read files ([{path, state}]) and diff ([{path, binary, hunks}], the hunks as in Diff).
- <ns>::Remote:<r>:<name>: read url; write url to set it (or make the remote). Write push a Ref id (<ns>::Ref:<r>:heads/main) to push that ref, or {"ref": that id, "force": true} to force it (a push is never forced unless you say force: true); write fetch true to fetch (the remote's branches appear as Refs of kind remote). pushed and fetched say {ok, message}: git's own words, also when it refused. Clone, push and fetch run in the background; the answer appears when git is done.
Nothing git does discards work: there is no reset, and a refusal changes nothing."#.replace("<ns>", ns)
}
