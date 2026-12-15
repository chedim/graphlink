//! The peer's pure edges: a funclet written as a dict, the chat's cells as arrivals, and the dish's result as the recall text.
use graphlink_petri::feed::{arrivals, funclet_from, recall_text};
use graphlink_petri::{Dish, Funclet, Pattern};
use serde_json::{json, Value as J};

fn cell(eid: &str, prop: &str, v: J) -> (String, String, J) { (eid.into(), prop.into(), v) }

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
fn whole_chat_messages_arrive_once_each_and_only_leaves_count() {
    let scan = vec![
        cell("membrane::Chat:main:message:100-a", "text", json!("hello Brenna")), cell("membrane::Chat:main:message:100-a", "sent_by", json!("person")), cell("membrane::Chat:main:message:100-a", "at", json!(100.0)),
        cell("membrane::Chat:main:message:100-a:body", "text", json!("a body, not a message")),
        cell("membrane::Chat:main:message:101-b", "text", json!("")),
    ];
    let mut seen = std::collections::HashSet::new();
    let got = arrivals(&scan, &mut seen);
    assert_eq!(got.len(), 1, "the body is not a message and an empty text is not an arrival yet: {got:?}");
    assert_eq!(got[0].0, "membrane::Chat:main:message:100-a");
    assert_eq!(got[0].1["kind"], json!("message"));
    assert_eq!(got[0].1["text"], json!("hello Brenna"));
    assert_eq!(got[0].1["by"], json!("person"));
    assert!(arrivals(&scan, &mut seen).is_empty(), "each message arrives once");
    let later = vec![cell("membrane::Chat:main:message:101-b", "text", json!("now it has text"))];
    assert_eq!(arrivals(&later, &mut seen).len(), 1, "the empty one arrives when its text does");
}

#[test]
fn the_recall_is_what_funclets_made_of_the_messages_not_the_messages_again() {
    let mut d = Dish::new(1);
    d.add_funclet(Funclet::new("who", vec![Pattern { name: "m".into(), fields: vec!["text".into()] }], &["m.topic = 'greeting'", "m.heard = 1", "this"], 1));
    let (_, props) = arrivals(&[cell("membrane::Chat:main:message:1-x", "text", json!("hi"))], &mut Default::default()).remove(0);
    d.add_object("membrane::Chat:main:message:1-x", props);
    d.step();
    let r = recall_text(&d, 20);
    assert!(r.contains("1-x") && r.contains("topic: greeting") && r.contains("heard: 1"), "{r}");
    assert!(!r.contains("hi") && !r.contains("kind"), "the message's own fields are in the chat already: {r}");
    assert_eq!(recall_text(&Dish::new(1), 20), "", "an empty dish says nothing");
}
