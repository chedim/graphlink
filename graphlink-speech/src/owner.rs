//! What the bridge needs of its link to the seat. The shared-memory `Peer` implements it; the tests' fake link does too (the bridge is tested with no regions).
use graphlink_core::link::Event;
use serde_json::Value as J;

pub trait Owner {
    /// Before the turn: the count of the seat's removals, to acknowledge after it.
    fn before(&self) -> u64;
    /// Takes what arrived and returns the events (the writes among them: the program decides each and calls [`Owner::reply`]).
    fn poll(&mut self) -> Result<Vec<Event>, String>;
    /// The verdict of a write that `poll` returned.
    fn reply(&mut self, wid: &str, refused: Option<String>) -> Result<(), String>;
    /// Whether the link is open (the program shows nothing before it is).
    fn is_open(&self) -> bool;
    /// Whether the other end is gone for good and the program should end.
    fn is_closed(&self) -> bool;
    /// Shows one prop of a node of this peer's namespace; a value it already shows is not shown again.
    fn publish(&mut self, eid: &str, prop: &str, value: &J) -> Result<(), String>;
    /// A node of this peer goes away.
    fn retire(&mut self, eid: &str) -> Result<(), String>;
    /// The ids of the nodes shown now.
    fn nodes(&self) -> Vec<String>;
    /// After the turn: acknowledge the seat's removals up to `seen`.
    fn after(&mut self, seen: u64) -> Result<(), String>;
}

impl Owner for crate::peer::Peer {
    fn before(&self) -> u64 { crate::peer::Peer::before(self) }
    fn poll(&mut self) -> Result<Vec<Event>, String> { crate::peer::Peer::poll(self) }
    fn reply(&mut self, wid: &str, refused: Option<String>) -> Result<(), String> { crate::peer::Peer::reply(self, wid, refused) }
    fn is_open(&self) -> bool { crate::peer::Peer::is_open(self) }
    fn is_closed(&self) -> bool { crate::peer::Peer::is_closed(self) }
    fn publish(&mut self, eid: &str, prop: &str, value: &J) -> Result<(), String> { crate::peer::Peer::publish(self, eid, prop, value) }
    fn retire(&mut self, eid: &str) -> Result<(), String> { crate::peer::Peer::retire(self, eid) }
    fn nodes(&self) -> Vec<String> { crate::peer::Peer::nodes(self) }
    fn after(&mut self, seen: u64) -> Result<(), String> { crate::peer::Peer::after(self, seen) }
}
