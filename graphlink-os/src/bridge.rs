//! The turn of the bridge: the observer's nodes into the peer's cells (only what changed is written; a node that is gone is retired), AND the host's
//! `Process` entities made writable: the seat launches, monitors and controls a program by writing
//! `<ns>::Process:<key>.<spawn|stop|signal|stdin>` (forwarded over the link). There is no shell: a process is argv only.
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
                // a constructor (`entity_create {spec:'os::Process:x', props:{spawn:{...}}}`) is the same one-shot spawn as `.spawn`
                if prop.is_empty() {
                    if let Some(spawn) = value.get("props").and_then(|p| p.get("spawn")) { return self.jobs.exec(key, "spawn", spawn, now); }
                    return Some(format!("{id}: a Process entity starts with `spawn` (or write {id}.spawn; a Process needs no other birth property)"));
                }
                self.jobs.exec(key, prop, value, now)
            }
            _ => Some(format!("{id} is read-only: only {prefix}<name>.<spawn|stop|signal|stdin> can be written")),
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
            if !changed(self.seen.get(&n.eid), &n.props) { seen.insert(n.eid.clone(), n.props.clone()); continue; }
            for (name, v) in &n.props {
                if let Err(e) = self.peer.publish(&n.eid, name, v) { self.warn("publish", &format!("cannot publish {}.{name} yet: {e}", n.eid)); }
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
To run a program, write {ns}::Process:<key>.spawn = {{\"id\": \"<your id>\", \"argv\": [\"/bin/echo\", \"hi\"]}}, where <key> is a new name of yours. argv is a list: there is no shell, \
so to use shell features run [\"/bin/sh\", \"-c\", \"<line>\"]. Optional: cwd, timeout_s, stdin. Read the answer on the same entity: status (running, exited, stopped), rc (the exit code), \
output and errors (what it printed). Control it with .stop = {{\"id\": ...}}, .signal = {{\"id\": ..., \"sig\": ...}}, .stdin = {{\"id\": ..., \"text\": ...}}; each write's receipt is `<verb>_result` on the entity. \
A Process is one-shot: after it exits it takes no more writes, so use a new key for the next program.")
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
    fn only_a_moved_read_time_is_not_a_change() {
        let prev = props(1, 1.0);
        assert!(!changed(Some(&prev), &props(1, 2.0)), "only observed_at moved: keep the cells");
        assert!(changed(Some(&prev), &props(2, 2.0)), "a settled value moved: republish");
        assert!(changed(None, &props(1, 2.0)), "a new node is a change");
    }
}
