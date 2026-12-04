//! The turn of the bridge: the observer's nodes into the peer's cells (only what changed is written; a node that is gone is retired), AND the ONE writable thing the host offers -- its SHELL.
//! The seat drives the shell by writing `<ns>::Shell:main.cmd = '<a line>'` (forwarded over the link): the bridge writes the line to the peer's persistent `bash` and, on the next turns,
//! publishes what it said as `<ns>::Shell:main.out/.err/.rc`. Every other write is refused (the rest of the reading is live). Nothing is read from the seat.
use crate::observe::{Node, Source};
use crate::peer::Peer;
use crate::shell::Shell;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use serde_json::Value as J;
use std::collections::HashSet;

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    sources: Vec<Box<dyn Source>>,
    warned: HashSet<String>,
    shell: Option<Shell>,
    /// what the shell said since the LAST LINE was run (a cell is state: it holds until the next line replaces it)
    said: (String, String),
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, sources: Vec<Box<dyn Source>>) -> Bridge {
        let shell = match Shell::open("bash") { Ok(s) => Some(s), Err(e) => { eprintln!("graphlink-os: no shell: {e}"); None } };
        Bridge { peer, ns: ns.to_string(), sources, warned: HashSet::new(), shell, said: (String::new(), String::new()) }
    }

    fn shell_eid(&self) -> String { format!("{}::Shell:main", self.ns) }

    /// One turn: take what the seat sent (a `cmd` write runs the shell; anything else is refused), and once the link is open make the cells say what the host says now.
    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let seen = self.peer.before();
        let events = self.peer.poll()?;
        for e in &events {
            if let Event::Op(Op::Wr { wid, id, prop, value }) = e {
                let refused = self.exec(id, prop, value);
                self.peer.reply(wid, refused)?;
            }
        }
        if self.peer.is_open() { self.sync(now); }
        if let Err(e) = self.peer.after(seen) { self.warn("reclaim", &format!("reclaiming slots: {e}")); }
        Ok(())
    }

    /// A forwarded write: the shell runs a `cmd` line (the receipt is `ok`); the output is published on later turns. Any other write is refused (this is a live reading).
    fn exec(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        if id == self.shell_eid() && prop == "cmd" {
            let Some(text) = value.as_str() else { return Some("Shell cmd must be a text (a line run by the shell)".into()) };
            // the pipe is always there: a shell that is gone (or never opened) is opened again by this write
            if !self.shell.as_ref().map(Shell::alive).unwrap_or(false) {
                match Shell::open("bash") { Ok(s) => self.shell = Some(s), Err(e) => return Some(format!("no shell is open on this host: {e}")) }
            }
            let Some(shell) = self.shell.as_ref() else { return Some("no shell is open on this host".into()) };
            let _ = shell.take();   // the output of the PREVIOUS line is dropped: the cells show the latest command's output
            self.said = (String::new(), String::new());
            return shell.run(text).err();
        }
        Some(format!("{id} is read-only: it is a live reading of the host; only {} .cmd can be written", self.shell_eid()))
    }

    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-os: {what}"); } }

    /// Observe, then write the changes and retire the gone. And publish the shell: what it said since the last turn, and whether it is still running.
    fn sync(&mut self, now: f64) {
        let mut nodes: Vec<Node> = Vec::new();
        for s in self.sources.iter_mut() { s.observe(&self.ns, now, &mut nodes); }
        if let Some(shell) = self.shell.as_ref() {
            let (out, err, rc) = shell.take();
            self.said.0.push_str(&out); self.said.1.push_str(&err);
            let mut n = Node::new(self.shell_eid()).set("out", self.said.0.clone()).set("err", self.said.1.clone()).set("alive", rc.is_none());
            n = n.set("rc", rc.map(J::from).unwrap_or(J::Null));
            nodes.push(n);
        }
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
