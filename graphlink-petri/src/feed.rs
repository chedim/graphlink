//! The peer's pure edges: what the seat sends in (a funclet as one dict; the chat's cells as arrivals) and what the peer says back (the dish's result as the recall text).
use crate::{Dish, Funclet, Pattern};
use serde_json::{Map, Value as J};
use std::collections::HashSet;

/// The seat's entity the recall is written to: peers cannot read each other's cells (the seat publishes only its own `membrane::` entities to a peer), so the reactor reads the recall here
/// (the peer's declaration grants it this one prefix: `grants: ["membrane::PetriRecall:"]`).
pub const RECALL_ID: &str = "membrane::PetriRecall:main";
pub fn recall_write(text: &str, n: u64) -> graphlink_core::frame::Op {
    graphlink_core::frame::Op::Wr { wid: format!("recall-{n}"), id: RECALL_ID.into(), prop: "text".into(), value: J::String(text.into()) }
}
pub const MESSAGES: &str = "membrane::Chat:main:message:";
/// The fields every message arrives with; the recall leaves them out (they are in the chat already).
const OWN: [&str; 4] = ["kind", "text", "by", "at"];

/// `{id, patterns: [{name, fields}], guard?, lines: [text], copies?}` is a funclet; no `copies` is one copy.
pub fn funclet_from(v: &J) -> Result<Funclet, String> {
    let id = v["id"].as_str().filter(|s| !s.is_empty()).ok_or("a funclet needs an `id` (a text)")?;
    let pats = v["patterns"].as_array().ok_or("a funclet needs `patterns`: [{name, fields}]")?;
    let patterns = pats.iter().map(|p| {
        let name = p["name"].as_str().ok_or("a pattern needs a `name`")?.to_string();
        let fields = p["fields"].as_array().ok_or("a pattern needs `fields` (a list of names)")?.iter()
            .map(|f| f.as_str().map(String::from).ok_or("a field name is a text")).collect::<Result<Vec<_>, _>>()?;
        Ok(Pattern { name, fields })
    }).collect::<Result<Vec<_>, &str>>()?;
    let lines = v["lines"].as_array().ok_or("a funclet needs `lines` (a list of texts)")?.iter()
        .map(|l| l.as_str().map(String::from).ok_or("a line is a text")).collect::<Result<Vec<_>, _>>()?;
    let mut f = Funclet { id: id.into(), patterns, guard: None, lines, copies: v["copies"].as_u64().unwrap_or(1) };
    if let Some(g) = v["guard"].as_str().filter(|g| !g.is_empty()) { f.guard = Some(g.to_string()); }
    Ok(f)
}

/// The seat's signal `Vm:<ns>.unprocessed` (the last PERSON message while it is unanswered, `{eid, text, sent_by, at}`: the chat is not a set of cells the seat can publish) as an arrival:
/// `(eid, {kind: 'message', text, by, at})`. A signal is delivered at least once, so a message arrives once (`seen`). Anything else, an answered (null) value and a message without text are not arrivals.
pub fn arrival_from_signal(eid: &str, prop: &str, value: &J, ns: &str, seen: &mut HashSet<String>) -> Option<(String, Map<String, J>)> {
    if eid != format!("Vm:{ns}") || prop != "unprocessed" { return None; }
    let id = value["eid"].as_str().filter(|s| !s.is_empty())?;
    let text = value["text"].as_str().filter(|s| !s.is_empty())?;
    if !seen.insert(id.to_string()) { return None; }
    let mut m = Map::new();
    m.insert("kind".into(), J::String("message".into()));
    m.insert("text".into(), J::String(text.into()));
    if let Some(by) = value["sent_by"].as_str() { m.insert("by".into(), J::String(by.into())); }
    if let Some(at) = value.get("at").filter(|a| a.is_number()) { m.insert("at".into(), at.clone()); }
    Some((id.to_string(), m))
}

/// What the funclets made of the arrivals, as lines for the reactor's window: each object that has a field of its own beyond what a message arrives with, `<id tail>: k: v, k: v`.
/// At most `cap` lines, the newest objects (by id) last.
pub fn recall_text(d: &Dish, cap: usize) -> String {
    let mut lines: Vec<String> = d.objects().into_iter().filter_map(|(id, o)| {
        let extra: Vec<String> = o.iter().filter(|(k, _)| !OWN.contains(&k.as_str())).map(|(k, v)| format!("{k}: {}", match v { J::String(s) => s.clone(), other => other.to_string() })).collect();
        if extra.is_empty() { None } else { Some(format!("{}: {}", id.strip_prefix(MESSAGES).unwrap_or(&id), extra.join(", "))) }
    }).collect();
    let n = lines.len();
    if n > cap { lines.drain(..n - cap); }
    lines.join("\n")
}
