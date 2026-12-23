//! Frames and version negotiation (docs/frames.md): the unit of ordering of the graph link and the ops it carries, as plain data. No I/O: a frame comes from JSON
//! (`Frame::decode`) and goes back to JSON (`Frame::encode`); what carries it is a transport's business.
use std::collections::BTreeMap;

use serde_json::{json, Map, Value as J};

/// The protocol version this crate writes by default.
pub const VERSION: u32 = 1;

/// Protocol v2, events only (docs/events-v2.md): `val` events with a replica per side, coalescing and chunks. Offered in `hello`'s `support` next to 1; a link speaks the highest both list.
pub const V2: u32 = 2;

/// Protocol v3, routing (docs/frames.md, "routing"): a `hello` may carry `seek`, the namespace the SENDER wants this link to reach. A router fronts it (says `ns` = it) and forwards;
/// offered next to 1 (and 2) by a client that wants a routed link and by a router. A link that did not agree on 3 ignores `seek`.
pub const V3: u32 = 3;

/// The peer pack a side says in its hello (docs/c1f-layers.md, "A peer pack"): its own pack's name and major version, and the packs (name, major) its pack imports. A link between a
/// peer that imports a pack and the peer that owns it is refused when the majors differ.
#[derive(Clone, Debug, PartialEq)]
pub struct PackInfo { pub name: String, pub major: u32, pub imports: Vec<(String, u32)> }

/// Where a link wants to go: the namespace to reach (`ns`), a time-to-live spent one per router, and the routers already on the way (a router that sees its own name here refuses a loop).
#[derive(Clone, Debug, PartialEq)]
pub struct Seek { pub ns: String, pub ttl: u32, pub path: Vec<String> }

/// What a `sub` or `unsub` names: one entity, or every entity under a prefix.
#[derive(Clone, Debug, PartialEq)]
pub enum Target { Id(String), Prefix(String) }

/// What a query selects: the entities under a prefix, or the entities of a class.
#[derive(Clone, Debug, PartialEq)]
pub enum QueryBy { Prefix(String), Class(String) }

/// What an upgrade moves the link to: a shared-memory transport (the region is named by the proposer, who made it, with the capacities it was made with), or another encoding.
#[derive(Clone, Debug, PartialEq)]
pub enum Proposal { Shm { name: String, ring_bytes: u64, slots: u64, key_cap: u32, val_cap: u32 }, Encoding(String) }

/// What a `val` says about its node.
#[derive(Clone, Debug, PartialEq)]
pub enum ValBody { Props(J), Gone, Refused(String) }

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// `token`: the sender's credential (a JWT string), when the receiving side asks for one; omitted from the wire when there is none.
    /// `seek` (v3): the namespace the sender wants this link to reach, so a router can front it; omitted from the wire when there is none
    Hello { ns: String, build: String, epoch: f64, have: BTreeMap<String, f64>, support: Vec<u32>, token: Option<String>, seek: Option<Seek>, pack: Option<PackInfo> },
    Failed { support: Vec<u32>, why: String },
    Sub { target: Target, props: Option<Vec<String>>, limit: Option<u64> },
    Unsub { target: Target },
    /// `rid` names the `read` this answers; a pushed value has none
    /// `t`: the round this value belongs to (docs/events-v2.md 2c); the receiver holds a round's values until its `End`. A value that answers a `read` has none.
    Val { id: String, r: f64, t: Option<u64>, rid: Option<String>, body: ValBody },
    /// closes the group of `Val`s of round `t`
    End { t: u64 },
    Read { id: String, props: Vec<String>, rid: String },
    Wr { wid: String, id: String, prop: String, value: J },
    /// what one setter run wrote to the owner's entities, applied by the owner as one run (all or none); answered by one `Res`
    WrBatch { wid: String, writes: Vec<(String, String, J)> },
    /// `refused: None` is `ok`
    Res { wid: String, refused: Option<String> },
    Bye { why: String },
    /// a paged query, answered by `Page` with the same `qid`
    Query { qid: String, by: QueryBy, after: Option<String>, limit: Option<u64> },
    Page { qid: String, rows: Vec<J>, next: Option<String>, total: Option<u64> },
    /// the owner's AUTHORED change feed since `since` (a seq), answered by `Page` with the same `qid` (each row {seq, eid, prop, new, by}): the input of a mind that batches what changed
    Changes { qid: String, since: f64 },
    /// subscribe to the owner's SIGNAL channel from `since` (docs/signals.md): the OWNER pushes one `signal` per change of a getter nothing else handles.
    /// One-shot and acked: the owner holds un-acked signals and re-sends them on `signals` (at-least-once per subscribed client); `since` is the last `seq` the peer acked (0 to start)
    Signals { since: f64 },
    /// one signal, pushed: a getter that NOTHING handles changed. `seq` is monotonic per owner; `by` is the CAUSE (the round-origin writer) so a mind ignores its own consequences; `value` the new value
    Signal { seq: f64, eid: String, cls: String, prop: String, value: J, by: String },
    /// the peer has consumed every signal up to `seq`: the owner may drop them
    Ack { seq: f64 },
    /// after a reconnect: the revision held per subscribed id, so the owner sends only what differs
    Resync { have: BTreeMap<String, f64> },
    /// the peer is hidden: the owner stops sending `val` and keeps only revisions; `Resync` wakes it
    Pause { have: BTreeMap<String, f64> },
    /// move the link to another transport or encoding (the counters go on); answered by `Upgraded` or `UpgradeRefused`
    Upgrade(Proposal),
    Upgraded(Proposal),
    UpgradeRefused { why: String },
    /// v2: one piece of the JSON text of ONE prop's value that does not fit a frame; the link reassembles the pieces (`gen` names the value, `part` counts from 0 up to `of` - 1) before the replica sees a whole value
    Chunk { id: String, r: f64, t: Option<u64>, prop: String, gen: u64, part: u32, of: u32, data: String },
    /// an op this version does not know, kept as it came
    Unknown(J),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame { pub v: u32, pub n: u64, pub ack: u64, pub ops: Vec<Op> }

/// The outcome of comparing the versions two peers speak.
#[derive(Clone, Debug, PartialEq)]
pub enum Negotiated { Speak(u32), Failed(Op) }

/// The highest version both lists contain; with none in common, the `failed` op to answer with (our list, sorted).
pub fn negotiate(ours: &[u32], theirs: &[u32]) -> Negotiated {
    let mut o = ours.to_vec(); o.sort_unstable(); o.dedup();
    let mut t = theirs.to_vec(); t.sort_unstable(); t.dedup();
    match o.iter().rev().find(|v| t.contains(v)) {
        Some(v) => Negotiated::Speak(*v),
        None => Negotiated::Failed(Op::Failed { why: format!("no protocol version in common: we speak {o:?}, you speak {t:?}"), support: o }),
    }
}

fn text(m: &Map<String, J>, op: &str, key: &str) -> Result<String, String> {
    m.get(key).and_then(J::as_str).map(str::to_string).ok_or_else(|| format!("`{op}` needs `{key}` (a string)"))
}
fn number(m: &Map<String, J>, op: &str, key: &str) -> Result<f64, String> {
    m.get(key).and_then(J::as_f64).ok_or_else(|| format!("`{op}` needs `{key}` (a number)"))
}
fn strings(v: &J, op: &str, key: &str) -> Result<Vec<String>, String> {
    v.as_array().and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect()).ok_or_else(|| format!("`{op}` needs `{key}` (a list of strings)"))
}
fn target(m: &Map<String, J>, op: &str) -> Result<Target, String> {
    match (m.get("id").and_then(J::as_str), m.get("prefix").and_then(J::as_str)) {
        (Some(id), None) => Ok(Target::Id(id.to_string())),
        (None, Some(p)) => Ok(Target::Prefix(p.to_string())),
        _ => Err(format!("`{op}` needs exactly one of `id` and `prefix`")),
    }
}
fn have(m: &Map<String, J>, op: &str) -> Result<BTreeMap<String, f64>, String> {
    m.get("have").and_then(J::as_object).ok_or_else(|| format!("`{op}` needs `have` (an object)"))?.iter()
        .map(|(k, v)| v.as_f64().map(|r| (k.clone(), r)).ok_or_else(|| format!("`{op}` `have` maps ids to numbers"))).collect()
}
fn put_have(m: &mut Map<String, J>, h: &BTreeMap<String, f64>) { m.insert("have".into(), J::Object(h.iter().map(|(k, r)| (k.clone(), json!(r))).collect())); }
fn seek_of(m: &Map<String, J>, op: &str) -> Result<Option<Seek>, String> {
    let Some(s) = m.get("seek") else { return Ok(None) };
    let o = s.as_object().ok_or_else(|| format!("`{op}` `seek` is an object"))?;
    let ns = o.get("ns").and_then(J::as_str).ok_or_else(|| format!("`{op}` `seek` needs `ns` (a string)"))?.to_string();
    let ttl = o.get("ttl").and_then(J::as_u64).ok_or_else(|| format!("`{op}` `seek` needs `ttl` (a non-negative integer)"))?;
    let ttl = u32::try_from(ttl).map_err(|_| format!("`{op}` `seek` `ttl` is too big"))?;
    let path = match o.get("path") {
        None => vec![],
        Some(J::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| format!("`{op}` `seek` `path` is a list of strings"))).collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(format!("`{op}` `seek` `path` is a list of strings")),
    };
    Ok(Some(Seek { ns, ttl, path }))
}
fn pack_of(m: &Map<String, J>, op: &str) -> Result<Option<PackInfo>, String> {
    let Some(s) = m.get("pack") else { return Ok(None) };
    let o = s.as_object().ok_or_else(|| format!("`{op}` `pack` is an object"))?;
    let name = o.get("name").and_then(J::as_str).ok_or_else(|| format!("`{op}` `pack` needs `name` (a string)"))?.to_string();
    let major = o.get("major").and_then(J::as_u64).and_then(|v| u32::try_from(v).ok()).ok_or_else(|| format!("`{op}` `pack` needs `major` (a small non-negative integer)"))?;
    let mut imports = vec![];
    for i in o.get("imports").and_then(J::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        let pair = i.as_array().filter(|a| a.len() == 2).ok_or_else(|| format!("`{op}` `pack` `imports` is a list of [name, major]"))?;
        let n = pair[0].as_str().ok_or_else(|| format!("`{op}` `pack` `imports` names are strings"))?;
        let v = pair[1].as_u64().and_then(|v| u32::try_from(v).ok()).ok_or_else(|| format!("`{op}` `pack` `imports` majors are small non-negative integers"))?;
        imports.push((n.to_string(), v));
    }
    Ok(Some(PackInfo { name, major, imports }))
}
fn put_pack(m: &mut Map<String, J>, p: &PackInfo) { m.insert("pack".into(), json!({"name": p.name, "major": p.major, "imports": p.imports})); }
fn put_seek(m: &mut Map<String, J>, s: &Seek) { m.insert("seek".into(), json!({"ns": s.ns, "ttl": s.ttl, "path": s.path})); }
fn proposal(m: &Map<String, J>, op: &str) -> Result<Proposal, String> {
    match (m.get("transport"), m.get("encoding")) {
        (Some(J::String(t)), None) if t == "shm" => {
            let num = |k: &str| m.get(k).and_then(J::as_u64).ok_or_else(|| format!("`{op}` of a shm transport needs `{k}` (a number)"));
            let (key_cap, val_cap) = (num("key_cap")?, num("val_cap")?);
            Ok(Proposal::Shm { name: text(m, op, "name")?, ring_bytes: num("ring_bytes")?, slots: num("slots")?, key_cap: u32::try_from(key_cap).map_err(|_| "`key_cap` is too big".to_string())?, val_cap: u32::try_from(val_cap).map_err(|_| "`val_cap` is too big".to_string())? })
        }
        (Some(J::String(t)), None) => Err(format!("`{op}`: a transport this library does not know: {t}")),
        (None, Some(J::String(e))) if e == "json" || e == "cbor" => Ok(Proposal::Encoding(e.clone())),
        (None, Some(e)) => Err(format!("`{op}`: an encoding this library does not know: {e}")),
        _ => Err(format!("`{op}` needs exactly one of `transport` and `encoding`")),
    }
}
fn put_proposal(m: &mut Map<String, J>, p: &Proposal) {
    match p {
        Proposal::Shm { name, ring_bytes, slots, key_cap, val_cap } => {
            m.insert("transport".into(), json!("shm")); m.insert("name".into(), json!(name)); m.insert("ring_bytes".into(), json!(ring_bytes));
            m.insert("slots".into(), json!(slots)); m.insert("key_cap".into(), json!(key_cap)); m.insert("val_cap".into(), json!(val_cap));
        }
        Proposal::Encoding(e) => { m.insert("encoding".into(), json!(e)); }
    }
}
fn put_target(m: &mut Map<String, J>, t: &Target) {
    match t { Target::Id(i) => { m.insert("id".into(), json!(i)); } Target::Prefix(p) => { m.insert("prefix".into(), json!(p)); } }
}

impl Op {
    fn decode(j: &J) -> Result<Op, String> {
        let m = j.as_object().ok_or("an op is a JSON object")?;
        let name = m.get("op").and_then(J::as_str).ok_or("an op needs `op` (a string)")?;
        Ok(match name {
            "hello" => {
                let support: Vec<u32> = m.get("support").and_then(J::as_array).map(|a| a.iter().filter_map(|x| x.as_u64().map(|x| x as u32)).collect()).unwrap_or_default();
                if support.is_empty() { return Err("`hello` needs `support`, a non-empty list of versions".into()); }
                let have = have(m, name)?;
                Op::Hello { ns: text(m, name, "ns")?, build: text(m, name, "build")?, epoch: number(m, name, "epoch")?, have, support, token: m.get("token").and_then(J::as_str).map(str::to_string), seek: seek_of(m, name)?, pack: pack_of(m, name)? }
            }
            "failed" => {
                let support = m.get("support").and_then(J::as_array).map(|a| a.iter().filter_map(|x| x.as_u64().map(|x| x as u32)).collect()).ok_or("`failed` needs `support` (a list)")?;
                Op::Failed { support, why: text(m, name, "why")? }
            }
            "sub" => Op::Sub {
                target: target(m, name)?,
                props: match m.get("props") { Some(p) => Some(strings(p, name, "props")?), None => None },
                limit: m.get("limit").and_then(J::as_u64),
            },
            "unsub" => Op::Unsub { target: target(m, name)? },
            "val" => {
                let body = if let Some(p) = m.get("props") { ValBody::Props(p.clone()) }
                    else if m.get("gone").and_then(J::as_bool) == Some(true) { ValBody::Gone }
                    else if let Some(why) = m.get("refused").and_then(J::as_str) { ValBody::Refused(why.to_string()) }
                    else { return Err("`val` needs `props`, `gone` or `refused`".into()); };
                Op::Val { id: text(m, name, "id")?, r: number(m, name, "r")?, t: m.get("t").and_then(J::as_u64), rid: m.get("rid").and_then(J::as_str).map(str::to_string), body }
            }
            "end" => Op::End { t: m.get("t").and_then(J::as_u64).ok_or("`end` needs `t` (a non-negative integer)")? },
            "read" => Op::Read { id: text(m, name, "id")?, props: strings(m.get("props").unwrap_or(&J::Null), name, "props")?, rid: text(m, name, "rid")? },
            "wr" if m.contains_key("writes") => {
                let list = m.get("writes").and_then(J::as_array).ok_or("`wr` `writes` is a list")?;
                let mut writes = Vec::with_capacity(list.len());
                for w in list {
                    let o = w.as_object().ok_or("a write is an object {id, prop, value}")?;
                    writes.push((text(o, name, "id")?, text(o, name, "prop")?, o.get("value").cloned().ok_or("a write needs `value`")?));
                }
                Op::WrBatch { wid: text(m, name, "wid")?, writes }
            }
            "wr" => Op::Wr { wid: text(m, name, "wid")?, id: text(m, name, "id")?, prop: text(m, name, "prop")?, value: m.get("value").cloned().ok_or("`wr` needs `value`")? },
            "res" => {
                let refused = match (m.get("refused").and_then(J::as_str), m.get("ok").and_then(J::as_bool)) {
                    (Some(why), _) => Some(why.to_string()),
                    (None, Some(true)) => None,
                    _ => return Err("`res` needs `ok` or `refused`".into()),
                };
                Op::Res { wid: text(m, name, "wid")?, refused }
            }
            "bye" => Op::Bye { why: text(m, name, "why")? },
            "upgrade" => Op::Upgrade(proposal(m, name)?),
            "upgraded" => Op::Upgraded(proposal(m, name)?),
            "upgrade_refused" => Op::UpgradeRefused { why: text(m, name, "why")? },
            "q" => {
                let by = match (m.get("prefix").and_then(J::as_str), m.get("class").and_then(J::as_str)) {
                    (Some(p), None) => QueryBy::Prefix(p.to_string()),
                    (None, Some(c)) => QueryBy::Class(c.to_string()),
                    _ => return Err("`q` needs exactly one of `prefix` and `class`".into()),
                };
                Op::Query { qid: text(m, name, "qid")?, by, after: m.get("after").and_then(J::as_str).map(str::to_string), limit: m.get("limit").and_then(J::as_u64) }
            }
            "page" => Op::Page {
                qid: text(m, name, "qid")?,
                rows: m.get("rows").and_then(J::as_array).cloned().ok_or("`page` needs `rows` (an array)")?,
                next: m.get("next").and_then(J::as_str).map(str::to_string),
                total: m.get("total").and_then(J::as_u64),
            },
            "changes" => Op::Changes { qid: text(m, name, "qid")?, since: number(m, name, "since")? },
            "signals" => Op::Signals { since: number(m, name, "since")? },
            "signal" => Op::Signal {
                seq: number(m, name, "seq")?,
                eid: text(m, name, "eid")?,
                cls: text(m, name, "cls")?,
                prop: text(m, name, "prop")?,
                value: m.get("value").cloned().ok_or("`signal` needs `value`")?,
                by: m.get("by").and_then(J::as_str).unwrap_or("").to_string(),
            },
            "ack" => Op::Ack { seq: number(m, name, "seq")? },
            "resync" => Op::Resync { have: have(m, name)? },
            "pause" => Op::Pause { have: have(m, name)? },
            "chunk" => {
                let n = |k: &str| m.get(k).and_then(J::as_u64).ok_or_else(|| format!("`chunk` needs `{k}` (a non-negative integer)"));
                let (part, of) = (u32::try_from(n("part")?).map_err(|_| "`part` is too big".to_string())?, u32::try_from(n("of")?).map_err(|_| "`of` is too big".to_string())?);
                if of == 0 || part >= of { return Err("`chunk` needs `part` < `of`".into()); }
                Op::Chunk { id: text(m, name, "id")?, r: number(m, name, "r")?, t: m.get("t").and_then(J::as_u64), prop: text(m, name, "prop")?, gen: n("gen")?, part, of, data: text(m, name, "data")? }
            }
            _ => Op::Unknown(j.clone()),
        })
    }

    /// The op as the JSON object the wire carries.
    pub fn encode(&self) -> J {
        let mut m = Map::new();
        let op = |name: &str, m: &mut Map<String, J>| { let mut o = Map::new(); o.insert("op".into(), json!(name)); o.extend(std::mem::take(m)); J::Object(o) };
        match self {
            Op::Hello { ns, build, epoch, have, support, token, seek, pack } => {
                if let Some(p) = pack { put_pack(&mut m, p); }
                if let Some(t) = token { m.insert("token".into(), json!(t)); }
                if let Some(s) = seek { put_seek(&mut m, s); }
                m.insert("ns".into(), json!(ns)); m.insert("build".into(), json!(build)); m.insert("epoch".into(), json!(epoch));
                put_have(&mut m, have); m.insert("support".into(), json!(support));
                op("hello", &mut m)
            }
            Op::Failed { support, why } => { m.insert("support".into(), json!(support)); m.insert("why".into(), json!(why)); op("failed", &mut m) }
            Op::Sub { target, props, limit } => {
                put_target(&mut m, target);
                if let Some(p) = props { m.insert("props".into(), json!(p)); }
                if let Some(l) = limit { m.insert("limit".into(), json!(l)); }
                op("sub", &mut m)
            }
            Op::Unsub { target } => { put_target(&mut m, target); op("unsub", &mut m) }
            Op::Val { id, r, t, rid, body } => {
                m.insert("id".into(), json!(id)); m.insert("r".into(), json!(r));
                if let Some(t) = t { m.insert("t".into(), json!(t)); }
                if let Some(q) = rid { m.insert("rid".into(), json!(q)); }
                match body { ValBody::Props(p) => { m.insert("props".into(), p.clone()); } ValBody::Gone => { m.insert("gone".into(), json!(true)); } ValBody::Refused(w) => { m.insert("refused".into(), json!(w)); } }
                op("val", &mut m)
            }
            Op::End { t } => { m.insert("t".into(), json!(t)); op("end", &mut m) }
            Op::Read { id, props, rid } => { m.insert("id".into(), json!(id)); m.insert("props".into(), json!(props)); m.insert("rid".into(), json!(rid)); op("read", &mut m) }
            Op::Wr { wid, id, prop, value } => { m.insert("wid".into(), json!(wid)); m.insert("id".into(), json!(id)); m.insert("prop".into(), json!(prop)); m.insert("value".into(), value.clone()); op("wr", &mut m) }
            Op::WrBatch { wid, writes } => {
                m.insert("wid".into(), json!(wid));
                m.insert("writes".into(), J::Array(writes.iter().map(|(id, prop, value)| json!({"id": id, "prop": prop, "value": value})).collect()));
                op("wr", &mut m)
            }
            Op::Res { wid, refused } => {
                m.insert("wid".into(), json!(wid));
                match refused { Some(w) => { m.insert("refused".into(), json!(w)); } None => { m.insert("ok".into(), json!(true)); } }
                op("res", &mut m)
            }
            Op::Bye { why } => { m.insert("why".into(), json!(why)); op("bye", &mut m) }
            Op::Upgrade(p) => { put_proposal(&mut m, p); op("upgrade", &mut m) }
            Op::Upgraded(p) => { put_proposal(&mut m, p); op("upgraded", &mut m) }
            Op::UpgradeRefused { why } => { m.insert("why".into(), json!(why)); op("upgrade_refused", &mut m) }
            Op::Query { qid, by, after, limit } => {
                m.insert("qid".into(), json!(qid));
                match by { QueryBy::Prefix(p) => { m.insert("prefix".into(), json!(p)); } QueryBy::Class(c) => { m.insert("class".into(), json!(c)); } }
                if let Some(a) = after { m.insert("after".into(), json!(a)); }
                if let Some(l) = limit { m.insert("limit".into(), json!(l)); }
                op("q", &mut m)
            }
            Op::Page { qid, rows, next, total } => {
                m.insert("qid".into(), json!(qid)); m.insert("rows".into(), json!(rows));
                if let Some(n) = next { m.insert("next".into(), json!(n)); }
                if let Some(t) = total { m.insert("total".into(), json!(t)); }
                op("page", &mut m)
            }
            Op::Changes { qid, since } => { m.insert("qid".into(), json!(qid)); m.insert("since".into(), json!(since)); op("changes", &mut m) }
            Op::Signals { since } => { m.insert("since".into(), json!(since)); op("signals", &mut m) }
            Op::Signal { seq, eid, cls, prop, value, by } => {
                m.insert("seq".into(), json!(seq)); m.insert("eid".into(), json!(eid)); m.insert("cls".into(), json!(cls));
                m.insert("prop".into(), json!(prop)); m.insert("value".into(), value.clone());
                if !by.is_empty() { m.insert("by".into(), json!(by)); }
                op("signal", &mut m)
            }
            Op::Ack { seq } => { m.insert("seq".into(), json!(seq)); op("ack", &mut m) }
            Op::Resync { have } => { put_have(&mut m, have); op("resync", &mut m) }
            Op::Pause { have } => { put_have(&mut m, have); op("pause", &mut m) }
            Op::Chunk { id, r, t, prop, gen, part, of, data } => {
                m.insert("id".into(), json!(id)); m.insert("r".into(), json!(r));
                if let Some(t) = t { m.insert("t".into(), json!(t)); } m.insert("prop".into(), json!(prop)); m.insert("gen".into(), json!(gen));
                m.insert("part".into(), json!(part)); m.insert("of".into(), json!(of)); m.insert("data".into(), json!(data));
                op("chunk", &mut m)
            }
            Op::Unknown(j) => j.clone(),
        }
    }
}

impl Frame {
    pub fn decode(j: &J) -> Result<Frame, String> {
        let m = j.as_object().ok_or("a frame is a JSON object")?;
        let num = |k: &str| m.get(k).and_then(J::as_u64).ok_or_else(|| format!("a frame needs `{k}`, a non-negative integer"));
        let ops = m.get("ops").and_then(J::as_array).ok_or("a frame needs `ops` (an array)")?.iter().map(Op::decode).collect::<Result<Vec<_>, _>>()?;
        Ok(Frame { v: num("v")? as u32, n: num("n")?, ack: num("ack")?, ops })
    }
    pub fn encode(&self) -> J { json!({"v": self.v, "n": self.n, "ack": self.ack, "ops": self.ops.iter().map(Op::encode).collect::<Vec<_>>()}) }
}
