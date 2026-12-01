//! The turn of the bridge: the observer's nodes into the peer's cells. Only what changed is written (the peer's `publish` skips a value it already shows), a node
//! that is not there any more is retired. The peer refuses the seat's writes (read-only) and nothing is read from the seat.
use crate::observe::{Node, Source};
use crate::peer::Peer;
use std::collections::HashSet;

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    sources: Vec<Box<dyn Source>>,
    warned: HashSet<String>,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, sources: Vec<Box<dyn Source>>) -> Bridge {
        Bridge { peer, ns: ns.to_string(), sources, warned: HashSet::new() }
    }

    /// One turn: take what the seat sent (a write is refused by the peer), and once the link is open make the cells say what the host says now.
    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let seen = self.peer.before();
        self.peer.poll()?;
        if self.peer.is_open() { self.sync(now); }
        if let Err(e) = self.peer.after(seen) { self.warn("reclaim", &format!("reclaiming slots: {e}")); }
        Ok(())
    }

    /// A problem is said once on stderr (the table full, say): the turn goes on and tries again at the next one, as the seat's own driver does for a cell that does not fit yet.
    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-os: {what}"); } }

    /// Observe, then write the changes and retire the gone. The set of live ids is what the sources returned this turn; a node that was shown and is not here now
    /// is gone (a process that ended, a mount that left, an interface that went down to nothing).
    fn sync(&mut self, now: f64) {
        let mut nodes: Vec<Node> = Vec::new();
        for s in self.sources.iter_mut() { s.observe(&self.ns, now, &mut nodes); }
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
