//! Protocol v2, the reader's side (docs/events-v2.md): a replica in the reader's own memory of what the other side exports, fed by `val` events (held per round until the round's `end`); transparent reassembly of `chunk`s
//! with a bound the owner of this end declares. Sans-I/O: `apply` takes an op and says what changed. a resync drops half-received values.
use std::collections::BTreeMap;

use serde_json::{json, Value as J};

use crate::frame::{Op, ValBody};

/// What the owner of this end declares: no default.
#[derive(Clone, Copy, Debug)]
pub struct ReaderLimits {
    /// the most bytes of values received in pieces and not yet whole, over all props of this link
    pub reassembly_bytes: usize,
}

/// One replicated entity: the revision last applied, the props a value arrived for, and the owner's refusal when it said one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entity { pub r: f64, pub props: BTreeMap<String, J>, pub refused: Option<String> }

/// What `apply` changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Change { Value { eid: String, props: Vec<String> }, Gone { eid: String }, Refused { eid: String, why: String } }

struct Partial { gen: u64, r: f64, of: u32, next: u32, buf: String }

/// What a read of a foreign entity sees: nothing has come yet (`Pending`), the owner's state is in and has no such entity (`Absent`), or its value.
#[derive(Debug)]
pub enum Seen<'a> { Pending, Absent, Value(&'a Entity) }

pub struct Replica { held: BTreeMap<u64, Vec<Op>>, synced: bool, limits: ReaderLimits, ents: BTreeMap<String, Entity>, partial: BTreeMap<(String, String), Partial>, partial_bytes: usize, newest_gen: BTreeMap<(String, String), u64> }

impl Replica {
    pub fn new(limits: ReaderLimits) -> Replica { Replica { held: BTreeMap::new(), synced: false, limits, ents: BTreeMap::new(), partial: BTreeMap::new(), partial_bytes: 0, newest_gen: BTreeMap::new() } }

    pub fn get(&self, eid: &str) -> Option<&Entity> { self.ents.get(eid) }

    /// The revision held per entity: what a `resync` says so the owner sends only what differs.
    pub fn have(&self) -> BTreeMap<String, f64> { self.ents.iter().map(|(k, e)| (k.clone(), e.r)).collect() }

    /// Bytes of values received in pieces and not yet whole.
    pub fn partial_bytes(&self) -> usize { self.partial_bytes }

    /// The ids of the replicated entities that start with `prefix`, in order.
    pub fn ids_under(&self, prefix: &str) -> Vec<&str> { self.ents.range(prefix.to_string()..).take_while(|(k, _)| k.starts_with(prefix)).map(|(k, _)| k.as_str()).collect() }

    pub fn len(&self) -> usize { self.ents.len() }
    pub fn is_empty(&self) -> bool { self.ents.is_empty() }

    /// A read of a foreign entity: a replica read, never a subscription.
    pub fn read(&self, eid: &str) -> Seen<'_> {
        match self.ents.get(eid) { Some(e) => Seen::Value(e), None if self.synced => Seen::Absent, None => Seen::Pending }
    }

    /// Apply `val` and `chunk`; any other op changes nothing here. A `val` of a round is held until that round's `end`, which applies the group whole.
    pub fn apply(&mut self, op: &Op) -> Vec<Change> {
        match op {
            Op::Val { t: Some(t), .. } => { self.held.entry(*t).or_default().push(op.clone()); vec![] }
            Op::End { t } => {
                self.synced = true;
                let group = self.held.remove(t).unwrap_or_default();
                group.iter().flat_map(|o| match o { Op::Val { id, r, body, .. } => self.val(id, *r, body), _ => vec![] }).collect()
            }
            Op::Val { id, r, body, .. } => self.val(id, *r, body),
            Op::Chunk { id, r, t, prop, gen, part, of, data } => self.chunk(id, *r, *t, prop, *gen, *part, *of, data),
            _ => vec![],
        }
    }

    /// What a reassembly came to: applied now, or held for the `end` of its round.
    fn settle(&mut self, id: &str, r: f64, t: Option<u64>, body: ValBody) -> Vec<Change> {
        match t {
            Some(t) => { self.held.entry(t).or_default().push(Op::Val { id: id.to_string(), r, t: Some(t), rid: None, body }); vec![] }
            None => self.val(&id.to_string(), r, &body),
        }
    }

    fn val(&mut self, id: &String, r: f64, body: &ValBody) -> Vec<Change> {
        match body {
            ValBody::Props(J::Object(m)) => { let props: Vec<String> = m.keys().cloned().collect(); self.merge(id, r, m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()); vec![Change::Value { eid: id.clone(), props }] }
            ValBody::Props(_) => vec![],
            ValBody::Gone => { self.drop_entity(id); vec![Change::Gone { eid: id.clone() }] }
            ValBody::Refused(why) => { self.ents.entry(id.clone()).or_default().refused = Some(why.clone()); vec![Change::Refused { eid: id.clone(), why: why.clone() }] }
        }
    }

    fn merge(&mut self, id: &str, r: f64, props: Vec<(String, J)>) {
        let e = self.ents.entry(id.to_string()).or_default();
        if r >= e.r { e.r = r; }
        e.refused = None;
        for (k, v) in props { e.props.insert(k, v); }
    }

    fn drop_entity(&mut self, id: &str) {
        self.ents.remove(id);
        let keys: Vec<_> = self.partial.keys().filter(|k| k.0 == id).cloned().collect();
        for k in keys { self.drop_partial(&k); }
    }

    fn drop_partial(&mut self, k: &(String, String)) { if let Some(p) = self.partial.remove(k) { self.partial_bytes -= p.buf.len(); } }

    /// A piece of a value. A value of a round is reassembled as the pieces arrive (the reassembly bound counts them) and held WHOLE until the round's `end`, as a `val` is.
    fn chunk(&mut self, id: &str, r: f64, t: Option<u64>, prop: &str, gen: u64, part: u32, of: u32, data: &str) -> Vec<Change> {
        let key = (id.to_string(), prop.to_string());
        let newest = self.newest_gen.get(&key).copied().unwrap_or(0);
        if gen < newest { return vec![]; }          // a late piece of an older value
        if part == 0 {
            self.drop_partial(&key);
            self.newest_gen.insert(key.clone(), gen);
            self.partial.insert(key.clone(), Partial { gen, r, of, next: 0, buf: String::new() });
        }
        let ok = matches!(self.partial.get(&key), Some(p) if p.gen == gen && p.next == part && p.of == of);
        if !ok { return vec![]; }                    // the start was dropped (a resync) or a piece is out of order: nothing to join
        if self.partial_bytes + data.len() > self.limits.reassembly_bytes {
            self.drop_partial(&key);
            let why = "value larger than the limit".to_string();
            return self.settle(id, r, t, ValBody::Refused(why));
        }
        let p = self.partial.get_mut(&key).unwrap();
        p.buf.push_str(data); p.next += 1; self.partial_bytes += data.len();
        if p.next < p.of { return vec![]; }
        let p = self.partial.remove(&key).unwrap();
        self.partial_bytes -= p.buf.len();
        match serde_json::from_str::<J>(&p.buf) {
            Ok(v) => self.settle(id, p.r, t, ValBody::Props(json!({ prop: v }))),
            Err(_) => self.settle(id, p.r, t, ValBody::Refused("a value that does not parse".to_string())),
        }
    }

    /// A resync (a new link, a changed epoch): what was half received (a value in pieces, a group without its `end`) is dropped; the owner replays current values.
    pub fn resync(&mut self) { self.partial.clear(); self.partial_bytes = 0; self.held.clear(); self.synced = false; }
}
