//! The model's own `<run>` clifflets (#1143): each is a node of the seat with a handful of cells (`code`, `result`, `finished`, ...). A peer's table has a fixed number of slots, and a node that
//! is never retired keeps them for ever: a seat that ran a few hundred of them logged "the table is full" and the mind went silent. Every clifflet is retired once it has answered.
use graphlink_core::frame::Op;
use graphlink_react::runs::Runs;
use serde_json::{json, Value as J};
use std::collections::HashMap;

fn is_retire(op: &Op, id: &str) -> bool { matches!(op, Op::Wr { id: i, prop, value, .. } if i == id && prop == "retire" && *value == json!(true)) }
fn rd(cells: &HashMap<(String, String), J>) -> impl Fn(&str, &str) -> Option<J> + '_ { move |i, p| cells.get(&(i.to_string(), p.to_string())).cloned() }

#[test]
fn a_run_clifflet_that_has_answered_is_retired_once() {
    let mut runs = Runs::new();
    runs.add("membrane::Cliff:mind:1".into(), Vec::new());
    let mut cells = HashMap::new();
    assert!(runs.step(&rd(&cells)).is_empty(), "no answer yet: nothing to retire");
    assert_eq!(runs.waiting(), 1);
    cells.insert(("membrane::Cliff:mind:1".to_string(), "result".to_string()), json!("null"));
    let ops = runs.step(&rd(&cells));
    assert_eq!(ops.len(), 1);
    assert!(is_retire(&ops[0], "membrane::Cliff:mind:1"), "{ops:?}");
    assert_eq!(runs.waiting(), 0);
    assert!(runs.step(&rd(&cells)).is_empty(), "it is retired once, not on every turn");
}

#[test]
fn a_run_clifflet_that_failed_is_retired_too() {
    let mut runs = Runs::new();
    runs.add("membrane::Cliff:mind:2".into(), Vec::new());
    let mut cells = HashMap::new();
    cells.insert(("membrane::Cliff:mind:2".to_string(), "error".to_string()), json!("refused: no code"));
    let ops = runs.step(&rd(&cells));
    assert!(ops.len() == 1 && is_retire(&ops[0], "membrane::Cliff:mind:2"), "{ops:?}");
}

#[test]
fn several_clifflets_are_retired_each_when_it_answers_and_in_any_order() {
    let mut runs = Runs::new();
    for n in 1..=3 { runs.add(format!("membrane::Cliff:mind:{n}"), Vec::new()); }
    let mut cells = HashMap::new();
    cells.insert(("membrane::Cliff:mind:3".to_string(), "result".to_string()), json!(1));
    let ops = runs.step(&rd(&cells));
    assert!(ops.len() == 1 && is_retire(&ops[0], "membrane::Cliff:mind:3"));
    assert_eq!(runs.waiting(), 2);
    cells.insert(("membrane::Cliff:mind:1".to_string(), "result".to_string()), json!(1));
    cells.insert(("membrane::Cliff:mind:2".to_string(), "error".to_string()), json!("x"));
    assert_eq!(runs.step(&rd(&cells)).len(), 2);
    assert_eq!(runs.waiting(), 0);
}
