//! A peer's side of protocol v2 (docs/events-v2.md): what the peer owns goes to the seat as coalesced `val` events (only for what the seat subscribed to, bounded by the numbers the peer's owner
//! declared), what the seat sends is kept in a replica the peer reads, an ack is owed for frames taken even when there is nothing to say, and a seat that stops acknowledging is dropped as
//! `overloaded`. Every peer crate had its own copy of the cell code; this is the one copy of the events code. Sans-I/O except for the rings it is handed.
use std::collections::BTreeMap;
use std::time::Instant;

use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::Op;
use graphlink_core::link::Link;
use graphlink_core::replica::{ReaderLimits, Replica};
use serde_json::{Map, Value as J};

use crate::Shm;
use graphlink_core::transport::Transport;

/// The four options a peer that speaks v2 takes (all or none).
pub const OPTIONS: [&str; 4] = ["--queue-bytes", "--window", "--stall-s", "--reassembly-bytes"];

/// The owner's numbers for a v2 link: no defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct V2Params {
    /// the bytes the ring may hold unsent before this peer stops encoding changes (they stay coalesced in the dirty set)
    pub queue_bytes: usize,
    /// the most frames sent and not yet acknowledged
    pub window: u64,
    /// seconds without the seat's ack advancing, with frames outstanding, after which the link is dropped as `overloaded`
    pub stall_s: f64,
    /// the most bytes of the seat's values received in pieces and not yet whole
    pub reassembly_bytes: usize,
}

impl V2Params {
    /// `get(option)` is the value of a command line option. None of the four given: `Ok(None)` (the peer speaks v1 only). Some but not all: an error naming the first missing one.
    pub fn parse(get: &dyn Fn(&str) -> Option<String>) -> Result<Option<V2Params>, String> {
        let given: Vec<Option<String>> = OPTIONS.iter().map(|o| get(o)).collect();
        if given.iter().all(|g| g.is_none()) { return Ok(None); }
        for (o, g) in OPTIONS.iter().zip(&given) { if g.is_none() { return Err(format!("missing {o} (the four options of v2 go together: {}; no default, it is the owner's number)", OPTIONS.join(", "))); } }
        let n = |i: usize| -> Result<f64, String> { given[i].as_ref().unwrap().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| format!("{}: {:?} is not a positive number", OPTIONS[i], given[i].as_ref().unwrap())) };
        Ok(Some(V2Params { queue_bytes: n(0)? as usize, window: n(1)? as u64, stall_s: n(2)?, reassembly_bytes: n(3)? as usize }))
    }
}

/// what the peer owns, as the owner of the link sees it
#[derive(Default)]
struct World { ents: BTreeMap<String, (f64, Map<String, J>)>, rev: f64 }
impl State for World {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> { self.ents.get(eid).cloned() }
    fn ids_under(&self, prefix: &str) -> Vec<String> { self.ents.range(prefix.to_string()..).take_while(|(k, _)| k.starts_with(prefix)).map(|(k, _)| k.clone()).collect() }
}

pub struct Side {
    world: World,
    owner: Owner,
    replica: Replica,
    t0: Instant,
}

impl Side {
    /// `frame_limit`: the ring's (`Shm::frame_limit`). `version`: what the link agreed. `now`: seconds on the caller's clock.
    pub fn new(p: V2Params, frame_limit: usize, version: u32, now: f64) -> Side {
        Side {
            world: World::default(),
            owner: Owner::new(OwnerLimits { queue_bytes: p.queue_bytes, window: p.window, stall_s: p.stall_s, frame_limit }, version, now),
            replica: Replica::new(ReaderLimits { reassembly_bytes: p.reassembly_bytes }),
            t0: Instant::now(),
        }
    }

    /// Seconds since this side was made: the clock `drive_now` uses.
    pub fn now(&self) -> f64 { self.t0.elapsed().as_secs_f64() }

    /// An op from the seat: its subscriptions and resync go to the owner half, its `val`s and `chunk`s to the replica; anything else is not this side's.
    pub fn on_op(&mut self, op: &Op) {
        match op {
            Op::Sub { target, props, .. } => self.owner.sub(target.clone(), props.clone(), &self.world),
            Op::Unsub { target } => self.owner.unsub(target),
            Op::Resync { have } => self.owner.resync(have, &self.world),
            Op::Val { .. } | Op::Chunk { .. } => { self.replica.apply(op); }
            _ => {}
        }
    }

    /// Set one prop of an entity this peer owns (the seat sees it if it subscribed). An unchanged value is not a change.
    pub fn publish(&mut self, eid: &str, prop: &str, value: &J) {
        if self.world.ents.get(eid).and_then(|(_, m)| m.get(prop)) == Some(value) { return; }
        self.world.rev += 1.0;
        let rev = self.world.rev;
        let e = self.world.ents.entry(eid.to_string()).or_insert((0.0, Map::new()));
        e.0 = rev;
        e.1.insert(prop.to_string(), value.clone());
        self.owner.changed(eid);
    }

    /// An entity this peer owns goes away: the seat is told `gone` if it had been sent the entity.
    pub fn retire(&mut self, eid: &str) {
        if self.world.ents.remove(eid).is_some() { self.owner.changed(eid); }
    }

    /// The ids of the entities this peer shows now.
    pub fn nodes(&self) -> Vec<String> { self.world.ents.keys().cloned().collect() }

    /// The latest value of a prop the seat sent, or `None`.
    pub fn read(&self, eid: &str, prop: &str) -> Option<J> { self.replica.get(eid).and_then(|e| e.props.get(prop).cloned()) }

    /// The owner's refusal of an entity (a value larger than the limit), when it said one.
    pub fn refused(&self, eid: &str) -> Option<String> { self.replica.get(eid).and_then(|e| e.refused.clone()) }

    /// What the seat sent whose entity id starts with `prefix`: `(entity id, prop, value)`.
    pub fn scan(&self, prefix: &str) -> Vec<(String, String, J)> {
        let mut out = vec![];
        for id in self.replica.ids_under(prefix) { if let Some(e) = self.replica.get(id) { for (k, v) in &e.props { out.push((id.to_string(), k.clone(), v.clone())); } } }
        out
    }

    /// One turn: the frames the dirty set makes (while the ring's queue is under the bound and the window is open), an ack-only frame when frames were taken and nothing else went out, and the
    /// stall rule. `took`: whether frames arrived from the seat this turn. A stall is an error (the seat was told `bye overloaded`).
    pub fn drive(&mut self, ctl: &mut Shm, link: &mut Link, now: f64, took: bool) -> Result<(), String> {
        let io = |e: String| format!("the control rings: {e}");
        let frames = self.owner.pump(&self.world, link, ctl.pending_bytes(), now);
        let sent = !frames.is_empty();
        for f in frames { ctl.send(&f).map_err(io)?; }
        if took && !sent && link.is_open() { let f = link.ack_frame()?; ctl.send(&f).map_err(io)?; }
        ctl.flush();
        if let Some(bye) = self.owner.check_stall(link, now) { let _ = ctl.send(&bye); ctl.flush(); return Err("the seat did not acknowledge frames for too long: overloaded".into()); }
        Ok(())
    }

    /// `drive` on this side's own clock.
    pub fn drive_now(&mut self, ctl: &mut Shm, link: &mut Link, took: bool) -> Result<(), String> { let now = self.now(); self.drive(ctl, link, now, took) }
}
