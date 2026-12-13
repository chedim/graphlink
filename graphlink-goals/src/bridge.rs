//! One turn of the goals peer: take the writes the seat forwards to `<ns>::...`, apply them to the durable goal graph, answer
//! each with its verdict, and publish the whole map (only changed cells) so the seat's field holds the replicas the reactor,
//! the page and Memo read. An entity removed from the state is retired from the peer's table.
use crate::peer::Peer;
use crate::state::State;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use std::collections::HashSet;

pub struct Bridge {
    peer: Peer,
    state: State,
    warned: HashSet<String>,
}

impl Bridge {
    pub fn new(peer: Peer, state: State) -> Bridge { Bridge { peer, state, warned: HashSet::new() } }
    pub fn peer(&self) -> &Peer { &self.peer }
    pub fn state(&self) -> &State { &self.state }
    pub fn state_mut(&mut self) -> &mut State { &mut self.state }

    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        self.state.tick(now)?;
        let seen = self.peer.before();
        let events = self.peer.poll()?;
        for e in &events {
            if let Event::Op(Op::Wr { wid, id, prop, value }) = e {
                let refused = self.state.apply(id, prop, value).err();
                self.peer.reply(wid, refused)?;
            }
        }
        if self.peer.is_open() { self.publish(); }
        self.peer.after(seen)
    }

    fn publish(&mut self) {
        let rows = self.state.rows();
        for (eid, props) in &rows {
            for (prop, value) in props {
                if let Err(e) = self.peer.publish(eid, prop, value) { self.warn("publish", &format!("cannot publish {eid}.{prop} yet: {e}")); }
            }
        }
        for eid in self.peer.nodes() {
            if !rows.contains_key(&eid) {
                if let Err(e) = self.peer.retire(&eid) { self.warn("retire", &format!("cannot retire {eid}: {e}")); }
            }
        }
    }

    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-goals: {what}"); } }
}
