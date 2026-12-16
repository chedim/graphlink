//! The turn of the bridge: what the seat wrote to an `Agent:<name>` runs (start, send, stop), and the agents' entities go into the peer's cells (only what changed is written; a node that is gone is retired).
use crate::agents::{Agents, Bins, Node};
use crate::peer::Peer;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use serde_json::Value as J;
use std::collections::HashMap;

pub struct Bridge { pub peer: Peer, pub ns: String, agents: Agents, seen: HashMap<String, Vec<(String, J)>>, warned: std::collections::HashSet<String> }

impl Bridge {
    pub fn new(peer: Peer, ns: &str, bins: Bins) -> Bridge { Bridge { peer, ns: ns.to_string(), agents: Agents::new(bins), seen: HashMap::new(), warned: Default::default() } }

    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let seen = self.peer.before();
        let events = self.peer.poll()?;
        for e in &events {
            if let Event::Op(Op::Wr { wid, id, prop, value }) = e {
                let refused = self.exec(id, prop, value, now);
                self.peer.reply(wid, refused)?;
            }
        }
        if self.peer.is_open() { self.agents.poll(now); self.sync(); }
        if let Err(e) = self.peer.after(seen) { self.warn(&format!("reclaiming slots: {e}")); }
        Ok(())
    }

    fn exec(&mut self, id: &str, prop: &str, value: &J, now: f64) -> Option<String> {
        match id.strip_prefix(&format!("{}::Agent:", self.ns)) {
            Some(name) if !name.is_empty() => self.agents.exec(name, prop, value, now),
            _ => Some(format!("{id} is read-only: only {}::Agent:<name>.<start|send|stop> can be written", self.ns)),
        }
    }

    fn warn(&mut self, what: &str) { if self.warned.insert(what.to_string()) { eprintln!("graphlink-agent: {what}"); } }

    fn sync(&mut self) {
        let nodes: Vec<Node> = self.agents.nodes(&self.ns);
        let mut live = std::collections::HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        for n in &nodes {
            live.insert(n.eid.clone());
            if self.seen.get(&n.eid) != Some(&n.props) {
                for (name, v) in &n.props { if let Err(e) = self.peer.publish(&n.eid, name, v) { self.warn(&format!("cannot publish {}.{name} yet: {e}", n.eid)); } }
            }
            seen.insert(n.eid.clone(), n.props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { self.warn(&format!("cannot retire {gone}: {e}")); } }
    }
}
