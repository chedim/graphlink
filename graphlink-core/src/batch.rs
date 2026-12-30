//! The writes a seat forwards to a peer: one `wr`, or the batch of one setter run (`Op::WrBatch`, the seat's door `entity_create` writes the props of a new entity in one run).
//! Every peer that takes seat writes goes through `writes` and `Writes::run`, so none drops the batch form: the writes are applied in order in one turn, and the peer answers ONE `res`.
use serde_json::Value as J;

use crate::frame::Op;
use crate::link::Event;

/// The writes of one `wr` frame op: its `wid` and the `(id, prop, value)` of each, in the order the setter run made them.
pub struct Writes<'a> { wid: &'a str, list: Vec<(&'a str, &'a str, &'a J)> }

/// `Some` when the event is a forwarded write, plain or batch.
pub fn writes(e: &Event) -> Option<Writes<'_>> {
    match e {
        Event::Op(Op::Wr { wid, id, prop, value }) => Some(Writes { wid, list: vec![(id, prop, value)] }),
        Event::Op(Op::WrBatch { wid, writes }) => Some(Writes { wid, list: writes.iter().map(|(i, p, v)| (i.as_str(), p.as_str(), v)).collect() }),
        _ => None,
    }
}

impl<'a> Writes<'a> {
    /// What the `res` answers.
    pub fn wid(&self) -> &'a str { self.wid }

    pub fn len(&self) -> usize { self.list.len() }

    pub fn is_empty(&self) -> bool { self.list.is_empty() }

    pub fn iter(&self) -> impl Iterator<Item = (&'a str, &'a str, &'a J)> + '_ { self.list.iter().copied() }

    /// The writes `f(id, prop)` picks go after the others, each group in its order (a peer whose one prop starts the entity, the `command` of a Process, wants it after the props that go with it).
    pub fn last(&mut self, f: impl Fn(&str, &str) -> bool) { self.list.sort_by_key(|(i, p, _)| f(i, p)); }

    /// Applies the writes in order with the peer's `apply` (`None` accepted, `Some(reason)` refused), in this turn. The first refusal stops the batch and is its one refusal.
    /// All or nothing, as far as the peer can undo: an entity the batch started (`made(id)` was false before its first write) is taken back with `discard(id)`, which forgets its
    /// draft and whatever the batch made of it; a write to an entity that was already made is applied when it is reached and stays (the peer cannot take it back).
    /// A plain `wr` is one write: `apply` alone, nothing to discard.
    pub fn run<T>(&self, peer: &mut T, made: fn(&T, &str) -> bool, apply: fn(&mut T, &str, &str, &J) -> Option<String>, discard: fn(&mut T, &str)) -> Option<String> {
        let mut fresh: Vec<&str> = vec![];
        for (n, (id, prop, value)) in self.list.iter().enumerate() {
            if self.list.len() > 1 && !self.list[..n].iter().any(|(i, _, _)| i == id) && !made(peer, id) { fresh.push(id); }
            if let Some(why) = apply(peer, id, prop, value) {
                for id in fresh { discard(peer, id); }
                return Some(why);
            }
        }
        None
    }
}
