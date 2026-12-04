//! What an OS source tells the bridge: a node and its props. The bridge writes only what changed (the peer skips a value it already shows) and retires what is gone.
use serde_json::Value as J;

/// One observed node: its entity id (`<ns>::<Class>:<key>`) and the props to publish, in order. `meta` adds the two props every node carries (`observed_at`, `source`).
#[derive(Clone, Debug, PartialEq)]
pub struct Node { pub eid: String, pub props: Vec<(String, J)> }

impl Node {
    pub fn new(eid: impl Into<String>) -> Node { Node { eid: eid.into(), props: Vec::new() } }
    pub fn set(mut self, name: &str, v: impl Into<J>) -> Node { self.props.push((name.to_string(), v.into())); self }
    /// The two props every node carries: when it was read and by which source. The bridge appends them last, so a change in the reading is never masked by them.
    pub fn meta(self, source: &str, now: f64) -> Node { self.set("observed_at", now).set("source", source) }
}

/// A source of observations: one kind of thing (the host, its cpu, memory, mounts, interfaces, processes). `observe` folds the nodes that exist NOW under `ns`
/// (ids built as `<ns>::<Class>:<key>`) into `out`; the bridge diffs them against the previous turn and publishes only the changes. A source that cannot read its
/// thing carries the failure as a `Source:<name>` node with an `error` prop, so a broken reading is visible, never silent.
pub trait Source { fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>); }

/// The entity id of a node of `class` with `key` under the namespace `ns`. Every id goes through here: an instance owns its namespace, so two instances (two
/// machines, or two on one seat) never collide (docs/osgraph.md, "Several machines").
pub fn entity_id(ns: &str, class: &str, key: &str) -> String { format!("{ns}::{class}:{key}") }

/// A source that could not read its thing this turn: `Source:<name>` with the reason and the time. The bridge keeps it live while the failure lasts and retires it
/// when the source answers again, so the seat can tell "not observed yet" from "observed and broken".
pub fn failed(ns: &str, name: &str, now: f64, why: &str) -> Node {
    Node::new(entity_id(ns, "Source", name)).set("error", why).set("ok", false).meta(&format!("os:{name}"), now)
}

/// The node a source writes when it is well, so the seat sees the source is on (and its last successful time), not only when it breaks.
pub fn health(ns: &str, name: &str, now: f64) -> Node {
    Node::new(entity_id(ns, "Source", name)).set("ok", true).set("error", None::<J>).meta(&format!("os:{name}"), now)
}
