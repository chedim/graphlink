//! The turn of the bridge: the observer's nodes into the peer's cells (only what changed is written; a node that is gone is retired), AND the host's
//! `Process` entities made writable: the seat launches, monitors and controls a program by writing
//! `<ns>::Process:<key>` (its creation starts the program) and `<ns>::Process:<key>.<stop|signal|stdin>` (forwarded over the link). There is no shell: a process is argv only.
use crate::observe::{Node, Source};
use crate::peer::Peer;
use crate::proc::Jobs;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use serde_json::Value as J;
use std::collections::{HashMap, HashSet};

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    sources: Vec<Box<dyn Source>>,
    warned: HashSet<String>,
    jobs: Jobs,
    /// The props last published per eid: a node whose settled props did not move keeps its cells.
    seen: HashMap<String, Vec<(String, J)>>,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, sources: Vec<Box<dyn Source>>, jobs: Jobs) -> Bridge {
        Bridge { peer, ns: ns.to_string(), sources, warned: HashSet::new(), jobs, seen: HashMap::new() }
    }

    /// One turn: take what the seat sent (a Process verb runs it; anything else is refused), reap/check the processes, and once the link is open make the cells
    /// say what the host says now.
    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let seen = self.peer.before();
        let events = self.peer.poll()?;
        for e in &events {
            if let Event::Op(Op::Wr { wid, id, prop, value }) = e {
                let refused = self.exec(id, prop, value, now);
                self.peer.reply(wid, refused)?;
            }
        }
        if self.peer.is_open() {
            self.jobs.reap(now);
            self.sync(now);
        }
        if let Err(e) = self.peer.after(seen) { self.warn("reclaim", &format!("reclaiming slots: {e}")); }
        Ok(())
    }

    /// A forwarded write: only the Process verbs are writable; everything else is a live reading.
    fn exec(&mut self, id: &str, prop: &str, value: &J, now: f64) -> Option<String> {
        let prefix = format!("{}::Process:", self.ns);
        match id.strip_prefix(&prefix) {
            Some(key) if !key.is_empty() => {
                // creating the entity IS the spawn: its birth props are the program (`{id, argv, ...}`)
                if prop.is_empty() {
                    return match value.get("props") { Some(spawn) => self.jobs.exec(key, "spawn", spawn, now), None => Some(format!("{id}: creating a Process starts the program: give its props {{id, argv, ...}}")) };
                }
                if prop == "spawn" { return Some(format!("{id}: a Process is started by creating it, there is no .spawn to write")); }
                self.jobs.exec(key, prop, value, now)
            }
            _ => Some(format!("{id} is read-only: only a new {prefix}<name> and {prefix}<name>.<stop|signal|stdin> can be written")),
        }
    }

    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-os: {what}"); } }

    /// Observe, then write the changes and retire the gone. The managed Processes are part of the live set, so the observer never retires them.
    fn sync(&mut self, now: f64) {
        let mut nodes: Vec<Node> = Vec::new();
        for s in self.sources.iter_mut() { s.observe(&self.ns, now, &mut nodes); }
        nodes.extend(self.jobs.nodes(&self.ns, now));
        nodes.push(Node::new(format!("{}::About:main", self.ns)).set("doc", ABOUT_DOC).set("text", about_text(&self.ns)));
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        for n in &nodes {
            live.insert(n.eid.clone());
            if let Some((meta_id, _)) = meta_node(&self.ns, n) { live.insert(meta_id); }
            if !changed(self.seen.get(&n.eid), &n.props) { seen.insert(n.eid.clone(), n.props.clone()); continue; }
            for (name, v) in &n.props {
                if let Err(e) = self.peer.publish(&n.eid, name, v) { self.warn("publish", &format!("cannot publish {}.{name} yet: {e}", n.eid)); }
            }
            if let Some((meta_id, m)) = meta_node(&self.ns, n) {
                if let Err(e) = self.peer.publish(&meta_id, "meta", &m) { self.warn("meta", &format!("cannot publish {meta_id} yet: {e}")); }
            }
            seen.insert(n.eid.clone(), n.props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) {
            if let Err(e) = self.peer.retire(&gone) { self.warn("retire", &format!("cannot retire {gone}: {e}")); }
        }
    }
}

/// What this peer says about itself, on `<ns>::About:main` (the doc is one line; the text is what a mind reads to use the peer).
const ABOUT_DOC: &str = "the computer Memo runs on: live readings of its processes, memory, disks and network, and a way to run programs";
fn about_text(ns: &str) -> String {
    format!("This peer is the computer. Its entities under {ns}:: are live readings of the host (Host, Cpu, Memory, Mount, Net, Process): read-only. \
To run a program, create {ns}::Process:<key> with {{\"id\": \"<your id>\", \"argv\": [\"/bin/echo\", \"hi\"]}}, where <key> is a new name of yours: creating it starts the program. argv is a list: there is no shell, \
so to use shell features run [\"/bin/sh\", \"-c\", \"<line>\"]. Optional: cwd, timeout_s, stdin. Read the answer on the same entity: status (running, exited, stopped), rc (the exit code), \
output and errors (what it printed). Control it with .stop = {{\"id\": ...}}, .signal = {{\"id\": ..., \"sig\": ...}}, .stdin = {{\"id\": ..., \"text\": ...}}; each write's receipt is `<verb>_result` on the entity. \
A Process is one-shot: after it exits it takes no more writes, so use a new key for the next program.")
}

/// The names of a node as the seat reads them (`meta('<ns>::<Class>:<key>')` there reads `<ns>::#meta:<Class>:<key>.meta`, pending until this is published): the class, its parents, the properties the node holds,
/// and, for a Process, the verbs the seat may write. None for an id that is not `<ns>::<Class>:<key>`.
pub fn meta_node(ns: &str, node: &Node) -> Option<(String, J)> {
    let rest = node.eid.strip_prefix(&format!("{ns}::"))?;
    let (class, _key) = rest.split_once(':')?;
    let mut properties: Vec<&str> = node.props.iter().map(|(k, _)| k.as_str()).collect();
    if class == "Process" { for n in ["output", "errors", "finished"] { if !properties.contains(&n) { properties.push(n); } } }   // a running program has not produced them: the seat reads them as pending
    let setters: Vec<J> = if class == "Process" { ["stop", "signal", "stdin"].iter().map(|v| serde_json::json!({"name": v, "prop": v})).collect() } else { vec![] };
    Some((format!("{ns}::#meta:{rest}"), serde_json::json!({
        "class": class, "parents": [class], "properties": properties, "getters": [], "setters": setters,
    })))
}

/// Whether a node's SETTLED props (all but `observed_at`) differ from what was last published: only then is it republished.
fn changed(prev: Option<&Vec<(String, J)>>, props: &[(String, J)]) -> bool {
    let settled = |ps: &[(String, J)]| -> Vec<(String, J)> { ps.iter().filter(|(k, _)| k != "observed_at").cloned().collect() };
    prev.map_or(true, |p| settled(p) != settled(props))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn props(a: i64, t: f64) -> Vec<(String, J)> {
        vec![("a".into(), json!(a)), ("source".into(), json!("os:fs")), ("observed_at".into(), json!(t))]
    }

    #[test]
    fn every_node_has_a_meta_the_seat_can_read_so_its_names_are_not_pending_for_ever() {
        // the seat's `meta('os::Class:key')` reads `os::#meta:Class:key`.meta, pending until the owner publishes it (docs/graph-link.md, "First read")
        let n = Node::new("os::Process:k").set("status", "exited").set("rc", 0).set("observed_at", 1.0);
        let (id, m) = meta_node("os", &n).expect("a Class:key node has a meta");
        assert_eq!(id, "os::#meta:Process:k");
        assert_eq!(m["class"], "Process");
        assert_eq!(m["parents"], json!(["Process"]));
        assert_eq!(m["properties"], json!(["status", "rc", "observed_at", "output", "errors", "finished"]), "the names of what a running program has not produced are listed too: the seat reads them as pending");
        assert_eq!(m["getters"], json!([]));
        // a Process is the one entity with setters: the verbs the model writes
        assert_eq!(m["setters"], json!([{"name": "stop", "prop": "stop"}, {"name": "signal", "prop": "signal"}, {"name": "stdin", "prop": "stdin"}]));
        let host = Node::new("os::Host:main").set("hostname", "h");
        assert_eq!(meta_node("os", &host).unwrap().1["setters"], json!([]));
        assert!(meta_node("os", &Node::new("os::nonsense")).is_none(), "an id with no class and key has no meta");
        assert!(meta_node("os", &Node::new("other::Host:main")).is_none(), "another namespace's node is not this peer's");
    }

    #[test]
    fn only_a_moved_read_time_is_not_a_change() {
        let prev = props(1, 1.0);
        assert!(!changed(Some(&prev), &props(1, 2.0)), "only observed_at moved: keep the cells");
        assert!(changed(Some(&prev), &props(2, 2.0)), "a settled value moved: republish");
        assert!(changed(None, &props(1, 2.0)), "a new node is a change");
    }
}
