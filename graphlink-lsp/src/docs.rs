//! The manager (docs/lsp.md): which files are watched, which server each goes to, and what the servers know about them as the nodes the bridge publishes. A turn is `tick`: take what the servers said,
//! send the files that changed on disk again, and say, per file, whether the answer is whole (`ready`).
use crate::server::{Server, State};
use graphlink_os::observe::Node;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A connection to a language server: its name (the `Server:<name>` entity), the extensions (no dot) it serves, and the command that starts it (an argv: there is no shell).
#[derive(Clone, Debug, PartialEq)]
pub struct ServerCfg { pub name: String, pub exts: Vec<String>, pub argv: Vec<String> }

pub struct Config {
    pub servers: Vec<ServerCfg>,
    pub root: Option<PathBuf>,
    pub max_docs: usize,
    /// the value size of the peer's regions: a list longer than fits is cut at its end (`truncated`)
    pub val_cap: usize,
}

struct Doc {
    ext: String,
    uri: String,
    /// the server's name, when one is configured for the extension
    server: Option<String>,
    version: i64,
    mtime: Option<SystemTime>,
    sym_req: Option<u64>,
    symbols: Option<Vec<J>>,
    diagnostics: Option<Vec<J>>,
    /// a final reason this file has no answers (no server, not on this machine) or a passing one (the server exited)
    error: Option<String>,
}

pub struct Lsp {
    cfg: Config,
    ns: String,
    servers: HashMap<String, Server>,
    /// a server that could not be started, and why
    failed: HashMap<String, String>,
    docs: BTreeMap<String, Doc>,
}

/// `file://` and the path with everything outside the unreserved set percent-encoded.
pub fn uri_of(path: &str) -> String {
    let mut s = String::from("file://");
    for b in path.bytes() { if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { s.push(b as char); } else { s.push_str(&format!("%{b:02X}")); } }
    s
}

const KINDS: [&str; 26] = ["file", "module", "namespace", "package", "class", "method", "property", "field", "constructor", "enum", "interface", "function", "variable", "constant", "string", "number", "boolean", "array", "object", "key", "null", "enum_member", "struct", "event", "operator", "type_parameter"];
pub fn kind_word(k: &J) -> &'static str { k.as_u64().and_then(|n| n.checked_sub(1)).and_then(|n| KINDS.get(n as usize)).copied().unwrap_or("unknown") }

fn position(p: &J) -> (i64, i64) { (p["line"].as_i64().unwrap_or(0) + 1, p["character"].as_i64().unwrap_or(0) + 1) }

/// The outline of a `documentSymbol` answer, flattened in file order: the hierarchical form (DocumentSymbol, with `children`) and the flat one (SymbolInformation, with `containerName`) both.
pub fn flatten_symbols(result: &J) -> Vec<J> {
    fn walk(s: &J, parent: &str, out: &mut Vec<J>) {
        let range = if s.get("range").is_some() { &s["range"] } else { &s["location"]["range"] };
        let ((l, c), (el, ec)) = (position(&range["start"]), position(&range["end"]));
        let name = s["name"].as_str().unwrap_or("");
        let parent = if s.get("range").is_some() { parent } else { s["containerName"].as_str().unwrap_or("") };
        out.push(json!({"name": name, "kind": kind_word(&s["kind"]), "line": l, "col": c, "end_line": el, "end_col": ec, "parent": parent}));
        if let Some(ch) = s["children"].as_array() { for c in ch { walk(c, name, out); } }
    }
    let mut out = Vec::new();
    if let Some(a) = result.as_array() { for s in a { walk(s, "", &mut out); } }
    out
}

fn diagnostic(d: &J) -> J {
    let ((l, c), (el, ec)) = (position(&d["range"]["start"]), position(&d["range"]["end"]));
    let severity = match d["severity"].as_u64() { Some(1) => "error", Some(2) => "warning", Some(3) => "info", Some(4) => "hint", _ => "error" };
    json!({"line": l, "col": c, "end_line": el, "end_col": ec, "severity": severity, "message": d["message"], "code": d["code"], "source": d["source"]})
}

/// Cuts a list at its end until it fits the value size; whether it was cut.
fn fit(list: &mut Vec<J>, cap: usize) -> bool {
    let limit = cap.saturating_sub(256);
    let mut cut = false;
    while !list.is_empty() && serde_json::to_string(&*list).map(|s| s.len()).unwrap_or(0) > limit { list.pop(); cut = true; }
    cut
}

impl Lsp {
    pub fn new(cfg: Config, ns: &str) -> Lsp { Lsp { cfg, ns: ns.to_string(), servers: HashMap::new(), failed: HashMap::new(), docs: BTreeMap::new() } }

    fn config_for(&self, ext: &str) -> Option<(String, Vec<String>)> { self.cfg.servers.iter().find(|c| c.exts.iter().any(|e| e == ext)).map(|c| (c.name.clone(), c.argv.clone())) }

    pub fn server_cfg(&self, name: &str) -> Option<ServerCfg> { self.cfg.servers.iter().find(|c| c.name == name).cloned() }

    /// Starts the server of `name` when it is not running (a server that exited is started again). Whether it is there.
    fn ensure_server(&mut self, name: &str, argv: &[String], dir: &Path) -> bool {
        if self.servers.get(name).map_or(false, |s| s.state != State::Exited) { return true; }
        let root = self.cfg.root.clone().unwrap_or_else(|| dir.to_path_buf());
        self.servers.remove(name);
        match Server::start(argv, &uri_of(&root.to_string_lossy())) {
            Ok(s) => { self.failed.remove(name); self.servers.insert(name.to_string(), s); true }
            Err(e) => { self.failed.insert(name.to_string(), e); false }
        }
    }

    /// Sends the current text of a doc to its server as a fresh open, and asks for its outline.
    fn open(&mut self, path: &str) {
        let Some(doc) = self.docs.get_mut(path) else { return };
        let Some(sname) = doc.server.clone() else { return };
        let Some(server) = self.servers.get_mut(&sname) else { return };
        let text = std::fs::read_to_string(path).unwrap_or_default();
        server.did_open(&doc.uri, &doc.ext, doc.version, &text);
        doc.sym_req = Some(server.document_symbols(&doc.uri));
        doc.symbols = None;
        doc.diagnostics = None;
    }

    /// Takes a file into the watch (idempotent). Refused: over `max_docs`, no such file, not a file.
    pub fn watch(&mut self, path: &str) -> Result<(), String> {
        if self.docs.contains_key(path) { return Ok(()); }
        if self.docs.len() >= self.cfg.max_docs { return Err(format!("the watch limit is reached ({} files: the owner's --max-docs)", self.cfg.max_docs)); }
        let meta = std::fs::metadata(path).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("no such file: {path}") } else { format!("cannot read {path}: {e}") })?;
        if !meta.is_file() { return Err(format!("not a file: {path}")); }
        std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
        let mut doc = Doc { ext: ext.clone(), uri: uri_of(path), server: None, version: 1, mtime: meta.modified().ok(), sym_req: None, symbols: None, diagnostics: None, error: None };
        match self.config_for(&ext) {
            None => { doc.error = Some(format!("no language server for .{ext}")); doc.symbols = Some(vec![]); doc.diagnostics = Some(vec![]); self.docs.insert(path.to_string(), doc); }
            Some((name, argv)) => {
                doc.server = Some(name.clone());
                self.docs.insert(path.to_string(), doc);
                let dir = Path::new(path).parent().map(Path::to_path_buf).unwrap_or_default();
                if self.ensure_server(&name, &argv, &dir) { self.open(path); }
            }
        }
        Ok(())
    }

    pub fn unwatch(&mut self, path: &str) {
        if let Some(doc) = self.docs.remove(path) {
            if let Some(s) = doc.server.and_then(|n| self.servers.get_mut(&n)) { s.did_close(&doc.uri); }
        }
    }

    /// Makes (or, under a name that is there, changes) a connection. Nothing is started: a server starts when a file needs it. The files already watched with an extension it serves are given to it now.
    /// Refused: no extension, no command, an extension another connection serves.
    pub fn connect(&mut self, name: &str, exts: Vec<String>, argv: Vec<String>) -> Result<(), String> {
        if name.is_empty() { return Err("a server needs a name".into()); }
        if exts.is_empty() { return Err("a server needs exts: the extensions it serves, e.g. [\"py\"]".into()); }
        if argv.is_empty() { return Err("a server needs argv: the command that starts it, as a list, e.g. [\"pyright-langserver\", \"--stdio\"]".into()); }
        for e in &exts { if let Some(o) = self.cfg.servers.iter().find(|c| c.name != name && c.exts.contains(e)) { return Err(format!(".{e} is already served by {}", o.name)); } }
        self.disconnect(name);
        self.cfg.servers.push(ServerCfg { name: name.to_string(), exts: exts.clone(), argv: argv.clone() });
        let mine: Vec<String> = self.docs.iter().filter(|(_, d)| exts.contains(&d.ext)).map(|(p, _)| p.clone()).collect();
        for path in mine {
            let dir = Path::new(&path).parent().map(Path::to_path_buf).unwrap_or_default();
            if let Some(d) = self.docs.get_mut(&path) { d.server = Some(name.to_string()); d.error = None; d.symbols = None; d.diagnostics = None; }
            if self.ensure_server(name, &argv, &dir) { self.open(&path); }
        }
        Ok(())
    }

    /// Stops the program and forgets the connection; the files it served stay watched and have no server.
    pub fn disconnect(&mut self, name: &str) {
        self.cfg.servers.retain(|c| c.name != name);
        self.servers.remove(name);
        self.failed.remove(name);
        for d in self.docs.values_mut().filter(|d| d.server.as_deref() == Some(name)) {
            d.server = None; d.sym_req = None;
            d.error = Some(format!("no language server for .{}", d.ext)); d.symbols = Some(vec![]); d.diagnostics = Some(vec![]);
        }
    }

    pub fn watched(&self) -> Vec<String> { self.docs.keys().cloned().collect() }

    /// One turn: what the servers said, the files that changed on disk, and the nodes that say how things stand.
    pub fn tick(&mut self, now: f64) -> Vec<Node> {
        for s in self.servers.values_mut() { s.poll(); }
        // a file that changed on disk is sent again in full (a server that is gone is started again: it is asked for something)
        let paths: Vec<String> = self.docs.keys().cloned().collect();
        for path in &paths {
            let Some(doc) = self.docs.get(path) else { continue };
            let Some(sname) = doc.server.clone() else { continue };
            let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
            if mtime == doc.mtime || mtime.is_none() { continue; }
            let Some((_, argv)) = self.config_for(&doc.ext) else { continue };
            let dir = Path::new(path).parent().map(Path::to_path_buf).unwrap_or_default();
            let was_up = self.servers.get(&sname).map_or(false, |s| s.state != State::Exited);
            let up = self.ensure_server(&sname, &argv, &dir);
            let doc = self.docs.get_mut(path).unwrap();
            doc.mtime = mtime;
            doc.version += 1;
            doc.error = None;
            if !up { continue; }
            if was_up {
                let text = std::fs::read_to_string(path).unwrap_or_default();
                let server = self.servers.get_mut(&sname).unwrap();
                server.did_change(&doc.uri, doc.version, &text);
                doc.sym_req = Some(server.document_symbols(&doc.uri));
                doc.symbols = None;
                doc.diagnostics = None;
            } else {
                // a restarted server has none of the files: it is given this one (and the others once their turn comes)
                self.open(path);
                let others: Vec<String> = self.docs.iter().filter(|(p, d)| *p != path && d.server.as_deref() == Some(&sname)).map(|(p, _)| p.clone()).collect();
                for o in others { self.open(&o); }
            }
        }
        // the answers
        for doc in self.docs.values_mut() {
            let Some(sname) = doc.server.clone() else { continue };
            let Some(server) = self.servers.get_mut(&sname) else { continue };
            if let Some(id) = doc.sym_req { if let Some(a) = server.answers.remove(&id) { doc.symbols = Some(flatten_symbols(&a["result"])); doc.sym_req = None; } }
            if let Some((v, list)) = server.diagnostics.get(&doc.uri) { if v.map_or(true, |v| v == doc.version) { doc.diagnostics = Some(list.iter().map(diagnostic).collect()); } }
            if server.state == State::Exited { doc.error = Some(format!("the language server exited: {}", server.error.clone().unwrap_or_default())); }
        }
        self.nodes(now)
    }

    fn nodes(&self, now: f64) -> Vec<Node> {
        let mut nodes = Vec::new();
        for c in &self.cfg.servers {
            let (state, error) = match (self.servers.get(&c.name), self.failed.get(&c.name)) {
                (Some(s), _) => (s.state.word(), s.error.clone()),
                (None, Some(e)) => ("absent", Some(e.clone())),
                (None, None) => ("idle", None),
            };
            nodes.push(Node::new(format!("{}::Server:{}", self.ns, c.name)).set("exts", c.exts.clone()).set("command", c.argv.join(" ")).set("state", state).set("error", error).meta("lsp", now));
        }
        for (path, doc) in &self.docs {
            let (mut diags, mut syms) = (doc.diagnostics.clone().unwrap_or_default(), doc.symbols.clone().unwrap_or_default());
            let truncated = fit(&mut diags, self.cfg.val_cap) | fit(&mut syms, self.cfg.val_cap);
            // not on this machine: the answer is final (there is no server to wait for)
            let absent = doc.server.as_ref().and_then(|n| if self.servers.get(n).is_none() { self.failed.get(n).map(|_| n.clone()) } else { None });
            let error = match &absent { Some(n) => Some(format!("the language server {n} is not on this machine: {}", self.failed[n])), None => doc.error.clone() };
            let exited = doc.server.as_ref().and_then(|n| self.servers.get(n)).map_or(false, |s| s.state == State::Exited);
            let ready = absent.is_some() || (!exited && doc.symbols.is_some() && doc.diagnostics.is_some());
            nodes.push(Node::new(format!("{}::Doc:{}", self.ns, path)).set("path", path.as_str()).set("server", doc.server.clone()).set("version", doc.version)
                .set("diagnostics", J::Array(diags)).set("symbols", J::Array(syms)).set("ready", ready).set("truncated", truncated).set("error", error).meta("lsp", now));
        }
        nodes
    }
}
