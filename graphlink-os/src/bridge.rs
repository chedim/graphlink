//! The turn of the bridge: the observer's nodes into the peer's cells (only what changed is written; a node that is gone is retired), AND the host's
//! `Process` entities made writable: the seat launches, monitors and controls a program by writing
//! `<ns>::Process:<key>.<spawn|stop|signal|stdin>` (forwarded over the link). There is no shell: a process is argv only.
use crate::observe::{Node, Source};
use crate::peer::Peer;
use crate::proc::Jobs;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use serde_json::Value as J;
use std::collections::HashSet;

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    sources: Vec<Box<dyn Source>>,
    warned: HashSet<String>,
    jobs: Jobs,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, sources: Vec<Box<dyn Source>>, jobs: Jobs) -> Bridge {
        Bridge { peer, ns: ns.to_string(), sources, warned: HashSet::new(), jobs }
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
            Some(key) if !key.is_empty() => self.jobs.exec(key, prop, value, now),
            _ => Some(format!("{id} is read-only: only {prefix}<name>.<spawn|stop|signal|stdin> can be written")),
        }
    }

    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-os: {what}"); } }

    /// Observe, then write the changes and retire the gone. The managed Processes are part of the live set, so the observer never retires them.
    fn sync(&mut self, now: f64) {
        let mut nodes: Vec<Node> = Vec::new();
        for s in self.sources.iter_mut() { s.observe(&self.ns, now, &mut nodes); }
        nodes.extend(self.jobs.nodes(&self.ns, now));
        let mut live: HashSet<String> = HashSet::new();
        for n in &nodes {
            live.insert(n.eid.clone());
            for (name, v) in &n.props {
                if let Err(e) = self.peer.publish(&n.eid, name, v) { self.warn("publish", &format!("cannot publish {}.{name} yet: {e}", n.eid)); }
            }
        }
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) {
            if let Err(e) = self.peer.retire(&gone) { self.warn("retire", &format!("cannot retire {gone}: {e}")); }
        }
    }
}
