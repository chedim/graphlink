//! A peer of the seat over the control rings, in protocol v2 (docs/events-v2.md). Every peer program had its own copy of this code; this is the one copy. The seat makes the rings `/gl-<name>-ctl` and says its
//! hello first; the peer attaches, answers, and from then on shows what it owns as coalesced `val` events and keeps what the seat exports in a replica it reads. Sans-I/O like the library: `poll` is called
//! by whoever owns the thread; nothing here blocks or starts a thread.
use graphlink_core::frame::{Op, V2};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use serde_json::Value as J;

use crate::v2::{Side, V2Params};
use crate::Shm;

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
    /// `name` is the peer's name in the seat's `peers` entry (the rings are `/gl-<name>-ctl`); `ns` is the namespace it owns; `build` says what the program is (its hello); `v2` is the owner's four numbers
    /// (docs/events-v2.md): no defaults.
    pub fn attach(name: &str, ns: &str, build: &str, v2: V2Params) -> Result<Peer, String> {
        let ctl = Shm::attach(format!("/gl-{name}-ctl"))?;
        let epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let link = Link::new(Me { ns: ns.into(), build: build.into(), epoch, support: vec![V2], initiator: false });
        let side = Side::new(v2, ctl.frame_limit(), V2, 0.0);
        Ok(Peer { ctl, link, side, hello_sent: false })
    }

    /// The token the seat made for this peer; it goes in the hello (the seat refuses a hello without one).
    pub fn with_token(mut self, token: String) -> Peer { self.link = self.link.with_token(token); self }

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

    /// Sends what this turn changed (so a change made during the turn does not wait for the next poll).
    pub fn drive(&mut self) -> Result<(), String> { self.side.drive_now(&mut self.ctl, &mut self.link, false) }

    pub fn is_open(&self) -> bool { self.link.is_open() }

    /// Whether the seat's end of the control rings has been dropped (the seat stopped): the peer should end.
    pub fn is_closed(&self) -> bool { self.ctl.is_closed() }

    /// Sets one prop of a node this peer owns; the seat is pushed it at the next turn (an unchanged value is not a change).
    pub fn publish(&mut self, eid: &str, prop: &str, value: &J) -> Result<(), String> { self.side.publish(eid, prop, value); Ok(()) }

    /// A node this peer owns goes away: the seat is told it is gone.
    pub fn retire(&mut self, eid: &str) -> Result<(), String> { self.side.retire(eid); Ok(()) }

    /// Retires every node this peer owns whose id starts with `prefix`.
    pub fn retire_prefix(&mut self, prefix: &str) -> Result<(), String> {
        let mut ids = self.side.nodes();
        ids.retain(|e| e.starts_with(prefix));
        ids.sort();
        for e in ids { self.retire(&e)?; }
        Ok(())
    }

    /// The ids of the nodes this peer shows now.
    pub fn nodes(&self) -> Vec<String> { self.side.nodes() }

    /// The verdict of a write the seat forwarded: the receipt goes back to the writer.
    pub fn reply(&mut self, wid: &str, refused: Option<String>) -> Result<(), String> {
        if !self.link.is_open() { return Ok(()); }
        self.send(vec![Op::Res { wid: wid.to_string(), refused }])
    }

    /// Sends ops that are not exports (a receipt, a write to the seat's node, a read).
    pub fn send(&mut self, ops: Vec<Op>) -> Result<(), String> {
        let frame = self.link.send(ops)?;
        self.ctl.send(&frame).map_err(|e| format!("the control rings: {e:?}"))
    }

    /// The latest value of a prop the seat exports, or `None` when it is not there (or is gone or refused).
    pub fn read(&self, eid: &str, prop: &str) -> Result<Option<J>, String> { Ok(self.side.read(eid, prop)) }

    /// What the seat's replica says, with a refusal told apart from absence: waiting for a refused value would be waiting for ever.
    pub fn seen(&self, eid: &str, prop: &str) -> Result<Seen, String> {
        Ok(match (self.side.read(eid, prop), self.side.refused(eid)) { (Some(v), _) => Seen::Live(v), (None, Some(why)) => Seen::Refused(why), _ => Seen::Absent })
    }

    /// What the seat exports whose node id starts with `prefix`: `(node id, prop, value)`.
    pub fn scan(&self, prefix: &str) -> Result<Vec<(String, String, J)>, String> { Ok(self.side.scan(prefix)) }
}
