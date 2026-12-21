//! Protocol v2, the owner's side (docs/events-v2.md): what the other side subscribed to, a DIRTY SET (the entities that changed since they were last sent: keys, not values), one `val`
//! per entity with its CURRENT props when a frame is made, a bounded queue (no encoding while the transport's queue is at the bound), a window of unacknowledged frames, the
//! stalled-reader rule on a clock the caller gives, resync by replay, and transparent chunking of a value that does not fit a frame. Sans-I/O: `pump` returns frames.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{Map, Value as J};

use crate::frame::{Frame, Op, Target, ValBody, V2};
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
    fn ids_under(&self, prefix: &str) -> Vec<String>;
}

struct SubSpec { target: Target, props: Option<Vec<String>> }

/// what a frame carries besides its ops: `{"v":2,"n":..,"ack":..,"ops":[]}`, with room to spare
const FRAME_OVERHEAD: usize = 96;

pub struct Owner {
    limits: OwnerLimits,
    version: u32,
    subs: Vec<SubSpec>,
    dirty: BTreeSet<String>,
    /// the revision last sent (or told by the reader's resync) per entity: what a `gone` needs
    sent: BTreeMap<String, f64>,
    chunks: VecDeque<Op>,
    /// ids the reader subscribed to that do not exist (and are not external getters): told gone once, not kept
    refused: BTreeSet<String>,
    gen: u64,
    progress_at: f64,
    last_acked: u64,
}

impl Owner {
    /// `version`: what the link agreed (chunks are v2 only). `now`: the caller's clock, in seconds.
    pub fn new(limits: OwnerLimits, version: u32, now: f64) -> Owner {
        Owner { limits, version, subs: vec![], dirty: BTreeSet::new(), sent: BTreeMap::new(), chunks: VecDeque::new(), refused: BTreeSet::new(), gen: 0, progress_at: now, last_acked: 0 }
    }

    fn matches(&self, eid: &str) -> bool { self.subs.iter().any(|s| match &s.target { Target::Id(i) => i == eid, Target::Prefix(p) => eid.starts_with(p.as_str()) }) }

    /// The reader subscribed: every entity it names that exists is dirty (its current value is sent).
    /// An id that does not exist yet is kept and sent when it does (the seat asks for a reply before the model has written it: the read stays pending). The one exception is a `#meta:` id of a
    /// thing that does not exist: the owner publishes a meta only for what exists, so it is told gone and not kept.
    pub fn sub(&mut self, target: Target, props: Option<Vec<String>>, state: &dyn State) {
        if let Target::Id(i) = &target {
            let meta = i.split_once("::").map_or(false, |(_, rest)| rest.starts_with("#meta:"));
            if meta && state.entity(i).is_none() { self.refused.insert(i.clone()); return; }
        }
        let ids = match &target { Target::Id(i) => vec![i.clone()], Target::Prefix(p) => state.ids_under(p) };
        self.subs.push(SubSpec { target, props });
        for id in ids { if state.entity(&id).is_some() { self.dirty.insert(id); } }
    }

    pub fn unsub(&mut self, target: &Target) {
        self.subs.retain(|s| &s.target != target);
        let keep: Vec<String> = self.dirty.iter().filter(|e| self.matches(e)).cloned().collect();
        self.dirty = keep.into_iter().collect();
        let keys: Vec<String> = self.sent.keys().filter(|e| !self.matches(e)).cloned().collect();
        for k in keys { self.sent.remove(&k); }
    }

    /// An entity changed (or went away): sent at the next `pump` if the reader subscribed to it.
    pub fn changed(&mut self, eid: &str) { if self.matches(eid) { self.dirty.insert(eid.to_string()); } }

    /// After a reconnect: `have` is the revision the reader holds per entity. What the reader already has is not sent again; what it has and no longer exists is told `gone`.
    pub fn resync(&mut self, have: &BTreeMap<String, f64>, state: &dyn State) {
        self.sent = have.clone();
        for (eid, r) in have {
            match state.entity(eid) { None => { self.dirty.insert(eid.clone()); } Some((now, _)) if now == *r => { self.dirty.remove(eid); } Some(_) => { self.dirty.insert(eid.clone()); } }
        }
    }

    fn wanted(&self, eid: &str) -> Option<Vec<String>> {
        let mut all = false; let mut names: Vec<String> = vec![];
        for s in &self.subs {
            let hit = match &s.target { Target::Id(i) => i == eid, Target::Prefix(p) => eid.starts_with(p.as_str()) };
            if !hit { continue; }
            match &s.props { None => all = true, Some(p) => names.extend(p.iter().cloned()) }
        }
        if all { None } else { Some(names) }
    }

    /// The frames to send now: while the transport's queue (`pending_bytes`, what it holds unsent) is under `queue_bytes` and fewer than `window` frames are unacknowledged, the next
    /// piece of a chunked value or the next dirty entity, as its CURRENT value. What does not go stays dirty and is read again when it is its turn.
    pub fn pump(&mut self, state: &dyn State, link: &mut Link, pending_bytes: usize, now: f64) -> Vec<Frame> {
        if link.outstanding() == 0 { self.progress_at = now; self.last_acked = link.acked_nonempty(); }
        let mut out = vec![];
        let mut bytes = pending_bytes;
        while bytes < self.limits.queue_bytes && link.outstanding() < self.limits.window {
            let frames_ops: Vec<Vec<Op>> = if let Some(c) = self.chunks.pop_front() { vec![vec![c]] }
                else if let Some(id) = self.refused.iter().next().cloned() { self.refused.remove(&id); vec![vec![Op::Val { id, r: 0.0, rid: None, body: ValBody::Gone }]] }
                else if let Some(eid) = self.dirty.iter().next().cloned() { self.dirty.remove(&eid); self.entity_ops(state, &eid) }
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
        let Some((r, mut props)) = state.entity(eid) else {
            if self.sent.remove(eid).is_some() { return vec![vec![Op::Val { id: eid.into(), r: 0.0, rid: None, body: ValBody::Gone }]]; }
            return vec![];
        };
        if let Some(names) = self.wanted(eid) { props.retain(|k, _| names.contains(k)); }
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
        let mut frames: Vec<Vec<Op>> = groups.into_iter().map(|g| vec![Op::Val { id: eid.into(), r, rid: None, body: ValBody::Props(J::Object(g)) }]).collect();
        for (prop, text) in big {
            // a newer value of the same prop replaces pieces still queued
            self.chunks.retain(|c| !matches!(c, Op::Chunk { id, prop: p, .. } if id == eid && *p == prop));
            if self.version >= V2 { self.chunk_value(eid, r, &prop, &text); }
            else { frames.push(vec![Op::Val { id: eid.into(), r, rid: None, body: ValBody::Refused("value larger than the limit".into()) }]); }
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
                let probe = Op::Chunk { id: eid.into(), r, prop: prop.into(), gen, part: 99_999, of: 100_000, data: s.clone() };
                if FRAME_OVERHEAD + probe.encode().to_string().len() <= self.limits.frame_limit || n == 1 { parts.push(s); break; }
                n = (n / 2).max(1); piece = piece.min(n);
            }
            at += n;
        }
        let of = parts.len() as u32;
        for (i, data) in parts.into_iter().enumerate() { self.chunks.push_back(Op::Chunk { id: eid.into(), r, prop: prop.into(), gen, part: i as u32, of, data }); }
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
