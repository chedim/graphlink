//! The petri peer's recall (`membrane::PetriRecall:main.text`, the seat's entity the peer writes: peers cannot read each other's cells; what the dish made of the messages) reaches the model's window by itself, FIRST in it after the graph's own recall.
use graphlink_react::handler::{subscriptions, with_petri};

#[test]
fn the_window_carries_the_dishs_recall_when_it_has_one_and_is_unchanged_when_it_has_none() {
    let w = with_petri("-- CHAT\nhello", Some("1-x: topic: greeting"));
    assert!(w.starts_with("-- PETRI RECALL"), "{w}");
    assert!(w.contains("1-x: topic: greeting") && w.ends_with("-- CHAT\nhello"), "{w}");
    for none in [None, Some(""), Some("  \n")] { assert_eq!(with_petri("-- CHAT\nhello", none), "-- CHAT\nhello"); }
}

#[test]
fn the_mind_subscribes_to_the_recall_cell_and_only_its_text() {
    let s = subscriptions("react");
    let r = s.iter().find(|(p, _)| p == "membrane::PetriRecall:main").expect("a subscription to the dish's recall");
    assert_eq!(r.1.as_deref(), Some(&["text".to_string()][..]));
}
