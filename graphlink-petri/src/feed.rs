//! The peer's pure edges: what the seat sends in (a funclet as one dict; the chat's cells as arrivals) and what the peer says back (the dish's result as the recall text).
use crate::{Dish, Funclet, Pattern};
use serde_json::{Map, Value as J};
use std::collections::HashSet;

pub const MESSAGES: &str = "membrane::Chat:main:message:";
/// The props of a chat message the peer subscribes to (the seat publishes ONLY these as cells).
pub const MESSAGE_PROPS: [&str; 3] = ["text", "sent_by", "at"];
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

/// The chat's cells (`(eid, prop, value)`) as the messages that have not arrived yet and have a text: `(eid, {kind: 'message', text, by, at})`. A message is a leaf under the prefix (its body has a colon).
pub fn arrivals(scan: &[(String, String, J)], seen: &mut HashSet<String>) -> Vec<(String, Map<String, J>)> {
    let mut msgs: std::collections::BTreeMap<&str, Map<String, J>> = Default::default();
    for (eid, prop, val) in scan {
        let Some(id) = eid.strip_prefix(MESSAGES) else { continue };
        if id.is_empty() || id.contains(':') || seen.contains(eid) { continue; }
        let m = msgs.entry(eid.as_str()).or_default();
        match prop.as_str() { "text" => { m.insert("text".into(), val.clone()); } "sent_by" => { m.insert("by".into(), val.clone()); } "at" => { m.insert("at".into(), val.clone()); } _ => {} }
    }
    let mut out = Vec::new();
    for (eid, mut m) in msgs {
        if m.get("text").and_then(J::as_str).map_or(true, str::is_empty) { continue; }
        m.insert("kind".into(), J::String("message".into()));
        seen.insert(eid.to_string());
        out.push((eid.to_string(), m));
    }
    out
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
