//! The GraphLink side: this program as a peer of the seat over the control rings the seat made (docs/claude-peer.md, docs/events-v2.md; copied from membrama's src/peer.rs, the minimum this peer uses: it should move into
//! the library). The seat makes the rings `/gl-<name>-ctl` and sends its hello first; the peer attaches, answers, and speaks protocol v2: what it owns goes to the seat as coalesced `val` events, what the
//! seat exports is kept in a replica the peer reads. Sans-I/O like the library: `poll` is called by whoever owns the thread; nothing here blocks or starts a thread.
use graphlink_core::frame::V2;
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_shm::v2::{Side, V2Params};
use graphlink_shm::Shm;
use serde_json::Value as J;

/// What the seat's replica says of a prop: its value, that it is not there (yet, or gone), or that the seat refused the value and why.
#[derive(Clone, Debug, PartialEq)]
pub enum Seen { Live(J), Absent, Refused(String) }

pub struct Peer {
    ctl: Shm,
    link: Link,
    side: Side,
    hello_sent: bool,
}

impl Peer {
    /// The token the seat made for this peer; it goes in the hello (the seat refuses a hello without one).
    pub fn with_token(mut self, token: String) -> Peer { self.link = self.link.with_token(token); self }

    /// `name` is the peer's name in the seat's `peers` fact (the rings are `/gl-<name>-ctl`); `ns` is the namespace it owns; `v2` is the owner's four numbers (docs/events-v2.md): no defaults.
    pub fn attach(name: &str, ns: &str, v2: V2Params) -> Result<Peer, String> {
        let ctl = Shm::attach(format!("/gl-{name}-ctl"))?;
        let epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let link = Link::new(Me { ns: ns.into(), build: format!("graphlink-claude {}", env!("CARGO_PKG_VERSION")), epoch, support: vec![V2], initiator: false });
        let side = Side::new(v2, ctl.frame_limit(), V2, 0.0);
        Ok(Peer { ctl, link, side, hello_sent: false })
    }

    /// Takes the frames that arrived, answers what the link answers, sends what changed, and returns the events (ops from the seat among them).
    pub fn poll(&mut self) -> Result<Vec<Event>, String> {
        let mut events = Vec::new();
        while let Some(frame) = self.ctl.recv().map_err(|e| format!("the control rings: {e:?}"))? {
            let (evs, reply) = self.link.receive(frame);
            if let Some(r) = reply { self.ctl.send(&r).map_err(|e| format!("the control rings: {e:?}"))?; }
            events.extend(evs);
        }
        // the seat spoke first; the link does not answer a hello by itself, so the peer sends its own once it has seen the seat's
        if !self.hello_sent && events.iter().any(|e| matches!(e, Event::Opened { .. })) {
            let hello = self.link.open();
            self.ctl.send(&hello).map_err(|e| format!("the control rings: {e:?}"))?;
            self.hello_sent = true;
        }
        for e in &events { if let Event::Op(op) = e { self.side.on_op(op); } }
        self.side.drive_now(&mut self.ctl, &mut self.link, !events.is_empty())?;
        Ok(events)
    }

    pub fn is_open(&self) -> bool { self.link.is_open() }

    /// Whether the seat's end of the control rings has been dropped (the seat stopped): the peer should end.
    pub fn is_closed(&self) -> bool { self.ctl.is_closed() }

    /// Sets one prop of a node this peer owns; the seat is pushed it at the next turn (an unchanged value is not a change).
    pub fn publish(&mut self, eid: &str, prop: &str, value: &J) -> Result<(), String> { self.side.publish(eid, prop, value); Ok(()) }

    /// A node this peer owns goes away (the seat retired the request it answered): the seat is told it is gone.
    pub fn retire(&mut self, eid: &str) -> Result<(), String> { self.side.retire(eid); Ok(()) }

    /// Retires every node this peer owns whose id starts with `prefix` (the chunk nodes of one reply).
    pub fn retire_prefix(&mut self, prefix: &str) -> Result<(), String> {
        let mut ids = self.side.nodes();
        ids.retain(|e| e.starts_with(prefix));
        ids.sort();
        for e in ids { self.retire(&e)?; }
        Ok(())
    }

    /// Sends what this turn changed (so a change made during the turn does not wait for the next poll).
    pub fn drive(&mut self) -> Result<(), String> { self.side.drive_now(&mut self.ctl, &mut self.link, false) }

    /// The latest value of a prop the seat exports, or `None` when it is not there (or is gone or refused).
    pub fn read(&self, eid: &str, prop: &str) -> Result<Option<J>, String> { Ok(self.side.read(eid, prop)) }

    /// What the seat's replica says, with a refusal told apart from absence: waiting for a refused value would be waiting for ever.
    pub fn seen(&self, eid: &str, prop: &str) -> Result<Seen, String> {
        Ok(match (self.side.read(eid, prop), self.side.refused(eid)) { (Some(v), _) => Seen::Live(v), (None, Some(why)) => Seen::Refused(why), _ => Seen::Absent })
    }

    /// What the seat exports whose node id starts with `prefix`: `(node id, prop, value)`.
    pub fn scan(&self, prefix: &str) -> Result<Vec<(String, String, J)>, String> { Ok(self.side.scan(prefix)) }
}
