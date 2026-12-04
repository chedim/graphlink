//! The frame counters (docs/frames.md, "Ordering"): `Inbox` decides what to do with the `n` of a frame taken from the peer, `Outbox` numbers the frames sent and keeps the
//! peer's acknowledgements. Plain counters, no I/O; what a gap means (resync, close) and how many unacknowledged frames are too many are the engine's decisions.
use std::collections::VecDeque;

use crate::frame::{Frame, Op};

/// What to do with a frame taken from the peer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Take {
    /// the next one: process it
    Accept,
    /// already taken (a retried request): drop it
    Duplicate,
    /// one or more frames before it were not taken; `expected` is the `n` that should have come
    Gap { expected: u64 },
}

/// The frames taken from one peer: counting starts at 1, so `ack` 0 means none yet.
#[derive(Clone, Debug, Default)]
pub struct Inbox { last: u64 }

impl Inbox {
    pub fn take(&mut self, n: u64) -> Take {
        if n <= self.last { Take::Duplicate }
        else if n == self.last + 1 { self.last = n; Take::Accept }
        else { Take::Gap { expected: self.last + 1 } }
    }
    /// The highest `n` taken: what the next frame sent to this peer carries as `ack`.
    pub fn ack(&self) -> u64 { self.last }
}

/// The frames sent to one peer.
#[derive(Clone, Debug, Default)]
pub struct Outbox { sent: u64, carried_ack: u64, acked: u64, outstanding: u64, acked_nonempty: u64, nonempty: VecDeque<(u64, u64)> }

impl Outbox {
    /// The next frame: numbered from 1, carrying what `inbox` has taken from the same peer.
    pub fn frame(&mut self, v: u32, inbox: &Inbox, ops: Vec<Op>) -> Frame {
        self.sent += 1;
        if !ops.is_empty() {
            self.outstanding += 1;
            match self.nonempty.back_mut() {
                Some((_, end)) if *end == self.sent - 1 => *end = self.sent,
                _ => self.nonempty.push_back((self.sent, self.sent)),
            }
        }
        self.carried_ack = inbox.ack();
        Frame { v, n: self.sent, ack: self.carried_ack, ops }
    }
    pub(crate) fn carried_ack(&self) -> u64 { self.carried_ack }
    /// The peer's `ack`: false (and nothing recorded) when it goes back or names a frame never sent.
    pub fn acked(&mut self, ack: u64) -> bool {
        if ack < self.acked || ack > self.sent { return false; }
        self.acked = ack;
        while let Some(&(start, end)) = self.nonempty.front() {
            if start > ack { break; }
            let last = end.min(ack);
            let count = last - start + 1;
            self.outstanding -= count;
            self.acked_nonempty += count;
            if last == end { self.nonempty.pop_front(); }
            else { self.nonempty.front_mut().unwrap().0 = last + 1; break; }
        }
        true
    }
    /// The highest of our frames the peer has acknowledged.
    pub fn acked_n(&self) -> u64 { self.acked }
    /// Frames sent and not yet acknowledged.
    pub fn unacked(&self) -> u64 { self.sent - self.acked }
    pub fn outstanding(&self) -> u64 { self.outstanding }
    pub fn acked_nonempty(&self) -> u64 { self.acked_nonempty }
}
