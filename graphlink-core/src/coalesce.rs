//! Protocol v2, the owner's side (docs/events-v2.md): what the owner EXPORTS (the state says which entities; the link reads no class names), a DIRTY SET (the entities that changed since
//! the last commit: keys, not values), the commit of a round (`commit(t)`: its dirty entities become the group `t`), one `val` per entity with its CURRENT props when a frame is made, a group closed by `end {t}`, a bounded queue (no encoding while the transport's queue is at the bound), a window of unacknowledged frames, the
//! stalled-reader rule on a clock the caller gives, resync by replay, and transparent chunking of a value that does not fit a frame. Sans-I/O: `pump` returns frames.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{Map, Value as J};

use crate::frame::{Frame, Op, ValBody, V2};
use crate::link::Link;

/// What the owner of a link declares with the peer: no default for any of them.
#[derive(Clone, Copy, Debug)]
pub struct OwnerLimits {
    /// the bytes the transport may hold unsent before the owner stops encoding from the dirty set
    pub queue_bytes: usize,
    /// the most frames sent and not yet acknowledged
    pub window: u64,
    /// seconds without the peer's `ack` advancing, with frames outstanding, after which the link is dropped as `overloaded`
    pub stall_s: f64,
    /// the most bytes of one encoded frame (for a ring: its size less 4)
    pub frame_limit: usize,
}

/// The owner's graph as the link sees it.
pub trait State {
    /// the entity's revision and props now; `None` when it does not exist
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)>;
    /// the ids of the entities that exist under `prefix`
    /// does the owner export this entity (its class is one its packs `EXPORT`)?
    fn is_exported(&self, eid: &str) -> bool;
    /// the ids of every exported entity that exists
    fn exported_ids(&self) -> Vec<String>;
}

/// what a frame carries besides its ops: `{"v":2,"n":..,"ack":..,"ops":[]}`, with room to spare
const FRAME_OVERHEAD: usize = 96;

pub struct Owner {
    limits: OwnerLimits,
    version: u32,
    /// changed since the last commit
    dirty: BTreeSet<String>,
    /// committed rounds not yet sent, oldest first; `open` says the front group has sent a `val`
    groups: VecDeque<(u64, BTreeSet<String>)>,
    open: bool,
    /// the front group has begun to go out (it is not merged into a newer round)
    started: bool,
    /// a digest of the props last sent per entity: a change that leaves them as they were sends nothing
    digest: BTreeMap<String, u64>,
    /// the revision last sent (or told by the reader's resync) per entity: what a `gone` needs
    sent: BTreeMap<String, f64>,
    chunks: VecDeque<Op>,
    gen: u64,
    progress_at: f64,
    last_acked: u64,
}

impl Owner {
    /// `version`: what the link agreed (chunks are v2 only). `now`: the caller's clock, in seconds.
    pub fn new(limits: OwnerLimits, version: u32, now: f64) -> Owner {
        Owner { limits, version, dirty: BTreeSet::new(), groups: VecDeque::new(), open: false, started: false, digest: BTreeMap::new(), sent: BTreeMap::new(), chunks: VecDeque::new(), gen: 0, progress_at: now, last_acked: 0 }
    }

    /// The peer joined: everything exported is its replay, one group (round 0).
    pub fn join(&mut self, state: &dyn State) {
        self.dirty.extend(state.exported_ids());
        // an owner that exports nothing yet still ends its first round: the reader's state is whole (a read of an entity it has not is absent), not pending for ever
        if self.dirty.is_empty() { self.groups.push_back((0, BTreeSet::new())); self.open = true; } else { self.commit(0); }
    }

    /// An entity changed (or went away): sent with the next commit, if it is exported.
    pub fn changed(&mut self, eid: &str) { self.dirty.insert(eid.to_string()); }

    /// A round is quiet: what changed in it is the group `t`. A round that changed nothing makes none. A group that has not begun to go out is merged with the next one (a reader that
    /// does not keep up costs one entry per entity, not one per round): the merged group is read at the state of the latest round, which is quiet, and carries its number.
    pub fn commit(&mut self, t: u64) {
        if self.dirty.is_empty() { return; }
        let set = std::mem::take(&mut self.dirty);
        let mergeable = self.groups.len() > 1 || !self.started;
        match self.groups.back_mut() {
            Some(g) if mergeable => { g.0 = t; g.1.extend(set); }
            _ => self.groups.push_back((t, set)),
        }
    }

    /// After a reconnect: `have` is the revision the reader holds per entity. What the reader already has is not sent again; what it has and no longer exists is told `gone`.
    pub fn resync(&mut self, have: &BTreeMap<String, f64>, state: &dyn State) {
        self.sent = have.clone();
        self.digest.clear();
        self.groups.clear(); self.open = false; self.started = false;
        self.dirty.extend(state.exported_ids().into_iter().filter(|e| have.get(e) != state.entity(e).map(|(r, _)| r).as_ref()));
        self.dirty.extend(have.keys().filter(|e| state.entity(e).is_none()).cloned());
        self.commit(0);
    }

    /// The frames to send now: while the transport's queue (`pending_bytes`, what it holds unsent) is under `queue_bytes` and fewer than `window` frames are unacknowledged, the next
    /// piece of a chunked value or the next entity of the oldest committed group, as its CURRENT value tagged with the group's round; when the group is empty and its chunks are out,
    /// its `end` (only if it sent a `val`). What does not go stays queued and is read again when it is its turn.
    pub fn pump(&mut self, state: &dyn State, link: &mut Link, pending_bytes: usize, now: f64) -> Vec<Frame> {
        if link.outstanding() == 0 { self.progress_at = now; self.last_acked = link.acked_nonempty(); }
        let mut out = vec![];
        let mut bytes = pending_bytes;
        while bytes < self.limits.queue_bytes && link.outstanding() < self.limits.window {
            let frames_ops: Vec<Vec<Op>> = if let Some(mut c) = self.chunks.pop_front() {
                    // the pieces of a value belong to the group being sent
                    if let (Op::Chunk { t: slot, .. }, Some((t, _))) = (&mut c, self.groups.front()) { *slot = Some(*t); }
                    vec![vec![c]]
                }
                else if let Some((t, set)) = self.groups.front_mut() {
                    let t = *t;
                    match set.pop_first() {
                        Some(eid) => {
                            self.started = true;
                            let mut ops = self.entity_ops(state, &eid);
                            for o in ops.iter_mut().flatten() { if let Op::Val { t: slot, .. } = o { *slot = Some(t); } }
                            self.open |= !ops.is_empty() || !self.chunks.is_empty();   // a group made only of the pieces of a big value still ends
                            // the last entity of the group carries its `end` when no piece of a chunked value is still to come
                            if self.open && self.chunks.is_empty() && self.groups.front().map_or(false, |g| g.1.is_empty()) {
                                if let Some(last) = ops.last_mut() { last.push(Op::End { t }); self.groups.pop_front(); self.started = false; self.open = false; }
                            }
                            ops
                        }
                        None => { self.groups.pop_front(); self.started = false; if std::mem::take(&mut self.open) { vec![vec![Op::End { t }]] } else { continue } }
                    }
                }
                else { break };
            for ops in frames_ops {
                let size = FRAME_OVERHEAD + ops.iter().map(|o| o.encode().to_string().len()).sum::<usize>();
                if let Ok(f) = link.send(ops) { bytes += size; out.push(f); } else { return out; }
            }
        }
        out
    }

    /// One entity, as one or more frames' worth of ops (props are grouped to fit the frame limit); a prop that alone does not fit is chunked (v2) or refused (v1).
    fn entity_ops(&mut self, state: &dyn State, eid: &str) -> Vec<Vec<Op>> {
        let Some((r, props)) = state.entity(eid) else {
            self.digest.remove(eid);
            if self.sent.remove(eid).is_some() { return vec![vec![Op::Val { id: eid.into(), r: 0.0, t: None, rid: None, body: ValBody::Gone }]]; }
            return vec![];
        };
        if !state.is_exported(eid) { return vec![]; }
        // props equal to what the reader was last sent (a run that was undone restores them): nothing to say
        let digest = { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); J::Object(props.clone()).to_string().hash(&mut h); h.finish() };
        if self.digest.insert(eid.to_string(), digest) == Some(digest) { return vec![]; }
        self.sent.insert(eid.to_string(), r);
        let budget = self.limits.frame_limit.saturating_sub(FRAME_OVERHEAD + eid.len() + 48);
        let (mut groups, mut cur, mut used): (Vec<Map<String, J>>, Map<String, J>, usize) = (vec![], Map::new(), 0);
        let mut big: Vec<(String, String)> = vec![];
        for (k, v) in props {
            let text = v.to_string();
            let size = k.len() + text.len() + 8;
            if size > budget { big.push((k, text)); continue; }
            if used + size > budget && !cur.is_empty() { groups.push(std::mem::take(&mut cur)); used = 0; }
            used += size; cur.insert(k, v);
        }
        if !cur.is_empty() { groups.push(cur); }
        let mut frames: Vec<Vec<Op>> = groups.into_iter().map(|g| vec![Op::Val { id: eid.into(), r, t: None, rid: None, body: ValBody::Props(J::Object(g)) }]).collect();
        for (prop, text) in big {
            // a newer value of the same prop replaces pieces still queued
            self.chunks.retain(|c| !matches!(c, Op::Chunk { id, prop: p, .. } if id == eid && *p == prop));
            if self.version >= V2 { self.chunk_value(eid, r, &prop, &text); }
            else { frames.push(vec![Op::Val { id: eid.into(), r, t: None, rid: None, body: ValBody::Refused("value larger than the limit".into()) }]); }
        }
        frames
    }

    /// Cut `text` into pieces that each fit a frame once encoded (a piece is halved until its op fits), queued in order.
    fn chunk_value(&mut self, eid: &str, r: f64, prop: &str, text: &str) {
        self.gen += 1;
        let gen = self.gen;
        let head = FRAME_OVERHEAD + eid.len() + prop.len() + 96;
        let mut piece = self.limits.frame_limit.saturating_sub(head).max(1);
        let chars: Vec<char> = text.chars().collect();
        let mut at = 0; let mut parts: Vec<String> = vec![];
        while at < chars.len() {
            let mut n = piece.min(chars.len() - at);
            loop {
                let s: String = chars[at..at + n].iter().collect();
                let probe = Op::Chunk { id: eid.into(), r, t: None, prop: prop.into(), gen, part: 99_999, of: 100_000, data: s.clone() };
                if FRAME_OVERHEAD + probe.encode().to_string().len() <= self.limits.frame_limit || n == 1 { parts.push(s); break; }
                n = (n / 2).max(1); piece = piece.min(n);
            }
            at += n;
        }
        let of = parts.len() as u32;
        for (i, data) in parts.into_iter().enumerate() { self.chunks.push_back(Op::Chunk { id: eid.into(), r, t: None, prop: prop.into(), gen, part: i as u32, of, data }); }
    }

    /// The stalled-reader rule, on the caller's clock: with frames outstanding and the peer's `ack` not advancing for `stall_s`, the `bye {overloaded}` frame to send (the link is closed;
    /// the reader reconnects and resyncs by replay). Nothing outstanding is never a stall.
    pub fn check_stall(&mut self, link: &mut Link, now: f64) -> Option<Frame> {
        let acked = link.acked_nonempty();
        if acked > self.last_acked { self.last_acked = acked; self.progress_at = now; }
        if link.outstanding() == 0 { self.progress_at = now; return None; }
        if now - self.progress_at >= self.limits.stall_s { Some(link.bye("overloaded")) } else { None }
    }
}
