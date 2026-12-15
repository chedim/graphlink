//! The peer's pure edges: a funclet written as a dict, the chat's cells as arrivals, and the dish's result as the recall text.
use graphlink_petri::feed::{arrival_from_signal, funclet_from, recall_text};
use graphlink_petri::{Dish, Funclet, Pattern};
use serde_json::json;

#[test]
fn a_funclet_is_one_dict_with_its_patterns_guard_lines_and_copies() {
    let f = funclet_from(&json!({"id": "greet", "patterns": [{"name": "m", "fields": ["text"]}], "guard": "m['text'] != ''", "lines": ["m.seen = 1"], "copies": 3})).unwrap();
    assert_eq!(f.id, "greet");
    assert_eq!(f.patterns, vec![Pattern { name: "m".into(), fields: vec!["text".into()] }]);
    assert_eq!(f.guard.as_deref(), Some("m['text'] != ''"));
    assert_eq!(f.copies, 3);
    assert_eq!(funclet_from(&json!({"id": "x", "patterns": [{"name": "m", "fields": []}], "lines": []})).unwrap().copies, 1, "no copies said: one");
    for bad in [json!({}), json!({"id": "x"}), json!({"id": "x", "patterns": "m", "lines": []}), json!({"id": "x", "patterns": [{"name": "m", "fields": []}], "lines": [3]})] {
        assert!(funclet_from(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_person_message_arrives_from_the_seats_unprocessed_signal_once_however_often_it_is_sent() {
    let v = json!({"eid": "membrane::Chat:main:message:100-a", "text": "hello Brenna", "sent_by": "person", "at": 100.0});
    let mut seen = std::collections::HashSet::new();
    let (eid, props) = arrival_from_signal("Vm:petri", "unprocessed", &v, "petri", &mut seen).expect("an arrival");
    assert_eq!(eid, "membrane::Chat:main:message:100-a");
    assert_eq!(props["kind"], json!("message"));
    assert_eq!(props["text"], json!("hello Brenna"));
    assert_eq!(props["by"], json!("person"));
    assert!(arrival_from_signal("Vm:petri", "unprocessed", &v, "petri", &mut seen).is_none(), "the signal is at-least-once: a message arrives once");
}

#[test]
fn other_signals_other_peers_and_empty_values_are_not_arrivals() {
    let v = json!({"eid": "membrane::Chat:main:message:1-x", "text": "hi", "sent_by": "person", "at": 1.0});
    let mut seen = std::collections::HashSet::new();
    assert!(arrival_from_signal("Vm:react", "unprocessed", &v, "petri", &mut seen).is_none(), "another peer's Vm");
    assert!(arrival_from_signal("Vm:petri", "beat", &v, "petri", &mut seen).is_none(), "another getter");
    assert!(arrival_from_signal("Vm:petri", "unprocessed", &json!(null), "petri", &mut seen).is_none(), "answered: the getter is null");
    assert!(arrival_from_signal("Vm:petri", "unprocessed", &json!({"eid": "m:1", "text": ""}), "petri", &mut seen).is_none(), "no text yet");
    assert!(arrival_from_signal("Vm:petri", "unprocessed", &json!({"eid": "", "text": "x"}), "petri", &mut seen).is_none(), "no id");
}

#[test]
fn the_recall_is_what_funclets_made_of_the_messages_not_the_messages_again() {
    let mut d = Dish::new(1);
    d.add_funclet(Funclet::new("who", vec![Pattern { name: "m".into(), fields: vec!["text".into()] }], &["m.topic = 'greeting'", "m.heard = 1", "this"], 1));
    let (_, props) = arrival_from_signal("Vm:petri", "unprocessed", &json!({"eid": "membrane::Chat:main:message:1-x", "text": "hi", "sent_by": "person", "at": 1.0}), "petri", &mut Default::default()).unwrap();
    d.add_object("membrane::Chat:main:message:1-x", props);
    d.step();
    let r = recall_text(&d, 20);
    assert!(r.contains("1-x") && r.contains("topic: greeting") && r.contains("heard: 1"), "{r}");
    assert!(!r.contains("hi") && !r.contains("kind"), "the message's own fields are in the chat already: {r}");
    assert_eq!(recall_text(&Dish::new(1), 20), "", "an empty dish says nothing");
}

#[test]
fn the_recall_goes_to_the_seat_as_one_write_on_its_own_entity() {
    use graphlink_core::frame::Op;
    let Op::Wr { wid, id, prop, value } = graphlink_petri::feed::recall_write("a: words: 3", 7) else { panic!("a write") };
    assert_eq!((id.as_str(), prop.as_str()), ("membrane::PetriRecall:main", "text"), "a seat entity: the seat publishes it to the reactor, which cannot read another peer's cells");
    assert_eq!(value, json!("a: words: 3"));
    assert!(wid.contains('7'), "{wid}");
}
