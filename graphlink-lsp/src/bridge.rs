//! The turn of the bridge (docs/lsp.md): what the seat wrote (create, edit and delete of Server and Doc entities) is taken or refused in the receipt of the write, the servers are turned, and the nodes
//! that say how things stand are written into the peer's cells (only what changed; a node that is gone is retired). The peer plumbing is graphlink-os's.
use crate::docs::Lsp;
use graphlink_core::batch;
use graphlink_os::observe::Node;
use graphlink_os::peer::Peer;
use serde_json::{json, Value as J};
use std::collections::{HashMap, HashSet};

pub struct LspBridge {
    pub peer: Peer,
    pub ns: String,
    lsp: Lsp,
    warned: HashSet<String>,
    /// the props last published per eid: a node whose settled props did not move keeps its cells
    seen: HashMap<String, Vec<(String, J)>>,
    /// a Server given only one of its two props so far (the seat may write them one by one): it is made when it has both
    drafts: HashMap<String, (Option<Vec<String>>, Option<Vec<String>>)>,
}

fn strings(v: &J) -> Option<Vec<String>> { v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()) }

impl LspBridge {
    pub fn new(peer: Peer, ns: &str, lsp: Lsp) -> LspBridge { LspBridge { peer, ns: ns.to_string(), lsp, warned: HashSet::new(), seen: HashMap::new(), drafts: HashMap::new() } }

    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, LspBridge::made, LspBridge::exec, LspBridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        if self.peer.is_open() { self.sync(now); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-lsp: {e}"); }
        Ok(())
    }

    /// A Server of this id is there (a refused batch takes back only a Server it began; a watched Doc stays).
    fn made(&self, id: &str) -> bool { id.strip_prefix(&format!("{}::Server:", self.ns)).is_none_or(|n| self.lsp.server_cfg(n).is_some()) }

    /// A refused batch takes back the Server it began: its draft, and the connection if it was made.
    fn discard(&mut self, id: &str) { if let Some(n) = id.strip_prefix(&format!("{}::Server:", self.ns)) { self.drafts.remove(n); self.lsp.disconnect(n); } }

    /// A forwarded write: the entities are managed as any entity is (create: a write of `props`, edit: a write of a prop, delete: `retire = true`). The refusal is the reason.
    fn exec(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let delete = prop == "retire" && value == &json!(true);
        if let Some(path) = id.strip_prefix(&format!("{}::Doc:", self.ns)).filter(|p| !p.is_empty()) {
            return if prop.is_empty() { self.lsp.watch(path).err() } else if delete { self.lsp.unwatch(path); None }
                else { Some(format!("{id} is read-only: a Doc's props are readings (create it to watch the file, delete it to stop)")) };
        }
        if let Some(name) = id.strip_prefix(&format!("{}::Server:", self.ns)).filter(|n| !n.is_empty()) {
            if delete { self.lsp.disconnect(name); return None; }
            let cur = self.lsp.server_cfg(name);
            let (exts, argv) = if prop.is_empty() {
                let p = &value["props"];
                (strings(&p["exts"]).unwrap_or_default(), strings(&p["argv"]).unwrap_or_default())
            } else if prop == "exts" || prop == "argv" {
                let v = match strings(value) { Some(v) => v, None => return Some(format!("{id}.{prop} is a list of texts")) };
                match cur {
                    Some(c) => if prop == "exts" { (v, c.argv) } else { (c.exts, v) },
                    None => {
                        // not made yet: this is one of the two writes that make it
                        let d = self.drafts.entry(name.to_string()).or_default();
                        if prop == "exts" { d.0 = Some(v); } else { d.1 = Some(v); }
                        let (e, a) = (d.0.clone(), d.1.clone());
                        match (e, a) { (Some(e), Some(a)) => { self.drafts.remove(name); (e, a) } _ => return None }
                    }
                }
            } else {
                return Some(format!("{id} is read-only but for exts and argv: its state, command and error are readings"));
            };
            return self.lsp.connect(name, exts, argv).err();
        }
        Some(format!("{id} is read-only: only {ns}::Doc:<path> and {ns}::Server:<name> are managed", ns = self.ns))
    }

    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-lsp: {what}"); } }

    fn sync(&mut self, now: f64) {
        let mut nodes: Vec<Node> = self.lsp.tick(now);
        nodes.push(Node::new(format!("{}::About:main", self.ns)).set("doc", ABOUT_DOC).set("text", about_text(&self.ns)));
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        for n in &nodes {
            live.insert(n.eid.clone());
            if let Some((meta_id, _)) = meta_node(&self.ns, n) { live.insert(meta_id); }
            if !changed(self.seen.get(&n.eid), &n.props) { seen.insert(n.eid.clone(), n.props.clone()); continue; }
            for (name, v) in &n.props { if let Err(e) = self.peer.publish(&n.eid, name, v) { self.warn("publish", &format!("cannot publish {}.{name} yet: {e}", n.eid)); } }
            if let Some((meta_id, m)) = meta_node(&self.ns, n) { if let Err(e) = self.peer.publish(&meta_id, "meta", &m) { self.warn("meta", &format!("cannot publish {meta_id} yet: {e}")); } }
            seen.insert(n.eid.clone(), n.props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { self.warn("retire", &format!("cannot retire {gone}: {e}")); } }
    }
}

const ABOUT_DOC: &str = "language servers for the files of this machine: a watched file's diagnostics and outline";
fn about_text(ns: &str) -> String {
    format!("This peer holds language servers. To get what one knows about a file: (1) create {ns}::Server:<name> with props {{\"exts\": [\"py\"], \"argv\": [\"pyright-langserver\", \"--stdio\"]}} (argv is a list: there is no shell; the program starts when a file needs it), \
(2) create {ns}::Doc:<absolute path> (no props) to watch the file, (3) read the Doc: `diagnostics` (line, col, severity, message), `symbols` (the outline: name, kind, line, col, parent) and `ready`. \
A Doc is not final until `ready` is true; `error` says why it has no answers (no server for the extension, the program is not on this machine). The peer keeps it in step with the file on disk. \
To stop: delete the Doc (set retire = true); to change a server edit its exts or argv; delete it to disconnect.")
}

/// The names of a node as the seat reads them: its class, the props it holds and the props the seat may write (a Server's `exts` and `argv`).
pub fn meta_node(ns: &str, node: &Node) -> Option<(String, J)> {
    let rest = node.eid.strip_prefix(&format!("{ns}::"))?;
    let (class, _key) = rest.split_once(':')?;
    let properties: Vec<&str> = node.props.iter().map(|(k, _)| k.as_str()).collect();
    let setters: Vec<J> = if class == "Server" { ["exts", "argv"].iter().map(|v| json!({"name": v, "prop": v})).collect() } else { vec![] };
    Some((format!("{ns}::#meta:{rest}"), json!({"class": class, "parents": [class], "properties": properties, "getters": [], "setters": setters})))
}

fn changed(prev: Option<&Vec<(String, J)>>, props: &[(String, J)]) -> bool {
    let settled = |ps: &[(String, J)]| -> Vec<(String, J)> { ps.iter().filter(|(k, _)| k != "observed_at").cloned().collect() };
    prev.map_or(true, |p| settled(p) != settled(props))
}
