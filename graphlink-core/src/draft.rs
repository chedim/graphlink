//! Entities a seat makes prop by prop. The seat's door (`entity_create`) writes the props of a new entity one by one (`(spec).[k] = value`), never as one create frame;
//! a peer that makes an entity from its props keeps what was written and makes the entity on the first turn in which no write to it arrived.
use serde_json::{Map, Value as J};
use std::collections::BTreeMap;

/// The props written so far to entities that do not exist yet, by id, with whether one was written in the turn that is passing.
#[derive(Default)]
pub struct Drafts(BTreeMap<String, (Map<String, J>, bool)>);

impl Drafts {
    pub fn new() -> Drafts { Drafts(BTreeMap::new()) }

    /// One prop written to an entity being made: kept, and the turn counts as one with a write.
    pub fn write(&mut self, id: &str, prop: &str, value: &J) {
        let d = self.0.entry(id.to_string()).or_insert_with(|| (Map::new(), false));
        d.0.insert(prop.to_string(), value.clone());
        d.1 = true;
    }

    /// Whether `id` is being made (a prop was written, the entity is not made yet).
    pub fn has(&self, id: &str) -> bool { self.0.contains_key(id) }

    /// The entity was deleted before it was made: what was written is forgotten.
    pub fn forget(&mut self, id: &str) { self.0.remove(id); }

    /// At the end of a turn: the entities with no write in it, with their props, are made (and no longer drafts); the others wait for the next turn.
    pub fn ready(&mut self) -> Vec<(String, Map<String, J>)> {
        let done: Vec<String> = self.0.iter().filter(|(_, d)| !d.1).map(|(k, _)| k.clone()).collect();
        for d in self.0.values_mut() { d.1 = false; }
        done.into_iter().filter_map(|k| self.0.remove(&k).map(|(p, _)| (k, p))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_props_are_made_on_the_first_turn_with_no_write_to_them() {
        let mut d = Drafts::new();
        d.write("a", "x", &json!(1));
        d.write("a", "y", &json!(2));
        assert!(d.has("a"));
        assert!(d.ready().is_empty(), "written in this turn: it waits");
        d.write("a", "z", &json!(3));
        assert!(d.ready().is_empty(), "written again: it waits");
        let made = d.ready();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].0, "a");
        assert_eq!(serde_json::Value::Object(made[0].1.clone()), json!({"x": 1, "y": 2, "z": 3}));
        assert!(!d.has("a") && d.ready().is_empty(), "made once");
    }

    #[test]
    fn a_deleted_draft_is_forgotten() {
        let mut d = Drafts::new();
        d.write("a", "x", &json!(1));
        d.forget("a");
        assert!(d.ready().is_empty() && d.ready().is_empty());
    }
}
