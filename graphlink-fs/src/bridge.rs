//! The turn of the bridge: the seat's edits of the graph are applied to the disk, then every attached file is read and what changed is published.
use crate::peer::Peer;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    root: PathBuf,
    /// the attached files (the entities of the graph): path relative to the root
    files: BTreeMap<String, ()>,
    /// the append acts made (`<path>:append:<n>` -> what they say about themselves): an act is delivered once
    acts: BTreeMap<String, (bool, String)>,
    seen: HashMap<String, Vec<(String, J)>>,
    /// what a file read as, by path, with the size and mtime it had: a file whose size and mtime did not move is not read again (a large file is read once per change)
    read: HashMap<String, ((u64, std::time::SystemTime), Vec<(String, J)>)>,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, root: PathBuf) -> Bridge { Bridge { peer, ns: ns.to_string(), root, files: BTreeMap::new(), acts: BTreeMap::new(), seen: HashMap::new(), read: HashMap::new() } }

    pub fn tick(&mut self, _now: f64) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Event::Op(Op::Wr { wid, id, prop, value }) = e {
                let refused = self.apply(id, prop, value);
                self.peer.reply(wid, refused)?;
            }
        }
        if self.peer.is_open() { self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-fs: {e}"); }
        Ok(())
    }

    /// The path an id names under the root, or why it is refused (`..`, an absolute path, an empty one).
    fn path_of(&self, id: &str) -> Result<(String, PathBuf), String> {
        let rel = id.strip_prefix(&format!("{}::File:", self.ns)).filter(|r| !r.is_empty()).ok_or_else(|| format!("{id}: only {}::File:<path> can be edited", self.ns))?;
        let p = Path::new(rel);
        if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) { return Err(format!("refused: {rel} is outside the root (a path is relative to it, with no ..)")); }
        Ok((rel.to_string(), self.root.join(p)))
    }

    /// One edit of the graph, made true on the disk. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        if let Some((rel, n)) = id.strip_prefix(&format!("{}::File:", self.ns)).and_then(|r| r.split_once(":append:")) { return self.act(rel, n, prop, value); }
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

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        let mut nodes: Vec<(String, Vec<(String, J)>)> = vec![];
        for rel in self.files.keys() {
            let path = self.root.join(rel);
            let mut props: Vec<(String, J)> = vec![];
            match std::fs::metadata(&path) {
                Ok(m) => {
                    let stamp = (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH));
                    if let Some((_, p)) = self.read.get(rel).filter(|(was, _)| *was == stamp) { props = p.clone(); } else {
                        props.push(("exists".into(), json!(true)));
                        props.push(("size".into(), json!(m.len())));
                        let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                        props.push(("mtime".into(), json!(mtime)));
                        match std::fs::read(&path).map(String::from_utf8) { Ok(Ok(text)) => props.push(("content".into(), json!(text))), Ok(Err(_)) => props.push(("error".into(), json!("not text"))), Err(e) => props.push(("error".into(), json!(e.to_string()))) }
                        self.read.insert(rel.clone(), (stamp, props.clone()));
                    }
                }
                Err(_) => { self.read.remove(rel); props.push(("exists".into(), json!(false))); }
            }
            nodes.push((format!("{}::File:{rel}", self.ns), props));
        }
        for (key, (ok, result)) in &self.acts {
            nodes.push((format!("{}::File:{key}", self.ns), vec![("result".into(), json!(result)), ("delivered".into(), json!(ok))]));
        }
        nodes.push((format!("{}::About:main", self.ns), vec![("doc".into(), json!(ABOUT_DOC)), ("text".into(), json!(about_text(&self.ns)))]));
        for (eid, props) in &nodes {
            live.insert(eid.clone());
            let meta_id = meta_id(&self.ns, eid);
            live.insert(meta_id.clone());
            if self.seen.get(eid) != Some(props) {
                for (name, v) in props { if let Err(e) = self.peer.publish(eid, name, v) { eprintln!("graphlink-fs: cannot publish {eid}.{name} yet: {e}"); } }
                let class = if eid.ends_with("::About:main") { "About" } else if eid.contains(":append:") { "Append" } else { "File" };
                let meta = json!({"class": class, "parents": [class], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": if class == "File" { json!([{"name": "content", "prop": "content"}]) } else { json!([]) }});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-fs: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid.clone(), props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-fs: cannot retire {gone}: {e}"); } }
    }
}

/// `<ns>::#meta:File:<path>` for `<ns>::File:<path>`: the names of a node as the seat reads them.
fn meta_id(ns: &str, eid: &str) -> String { format!("{ns}::#meta:{}", eid.strip_prefix(&format!("{ns}::")).unwrap_or(eid)) }

const ABOUT_DOC: &str = "the files under the seat's folder: read, write and append";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    "This peer is a folder. A file under its root is <ns>::File:<path>, a path relative to the root (an absolute path or one with .. is refused). Create it with content to write the file, or without content to attach a file that exists; write content to replace it; delete the entity to delete the file. Read exists, size, mtime and content on the entity (error says \"not text\" for a file that is not text). To append, create <ns>::File:<path>:append:<n> with text; it says delivered and result on itself.".replace("<ns>", ns)
}
