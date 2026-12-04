//! The mind's name (#1143): the prompt carries it, and while it is the default the mind is told to ask the person for a real one. The name is read from the graph (the `Setting:chat.name` a person
//! writes, else the seat's `seat_name` fact), so it follows a rename with no restart; `system_prompt` renders it.
use graphlink_react::handler::{owed_from, subscriptions, system_prompt, user_message};

#[test]
fn the_prompt_names_the_mind() {
    let p = system_prompt("Memo");
    assert!(p.starts_with("-- Your name is Memo."), "{p}");
    assert!(!p.contains("default name"), "a real name carries no rename clause");
}

#[test]
fn the_default_name_asks_for_a_rename() {
    let p = system_prompt("Bob");
    assert!(p.contains("Your name is Bob"), "{p}");
    assert!(p.contains("default name"), "while it is the default the mind asks: {p}");
    assert!(p.contains("Setting:chat.name"), "and it is told where to save the chosen one: {p}");
}

#[test]
fn the_name_sources_are_subscribed() {
    let subs = subscriptions("react");
    for eid in ["Setting:chat.name", "Boot:seat", "Banner:admin:main"] { assert!(subs.iter().any(|(p, _)| p == eid), "the mind reads its state from {eid}"); }
}

#[test]
fn a_message_is_doctrine_then_banner_then_changes() {
    let with = user_message(Some("doing: X\nnext: Y"), "-- rows");
    assert!(with.starts_with("<banner>\ndoing: X\nnext: Y\n</banner>\n<window>\n-- rows\n</window>"), "{with}");
    let without = user_message(None, "-- rows");
    assert!(!without.contains("<banner>"), "no banner written: no banner block: {without}");
    assert_eq!(without, "<window>\n-- rows\n</window>");
}

#[test]
fn a_waiting_message_is_found_in_the_replica_not_the_feed() {
    use serde_json::json;
    let m = |id: &str, prop: &str, v: serde_json::Value| (format!("membrane::Chat:main:message:{id}"), prop.to_string(), v);
    let scan = vec![
        m("p1", "queued", json!(true)), m("p1", "text", json!("are you there?")),
        m("p2", "queued", json!(true)), m("p2", "delivered", json!(true)), m("p2", "text", json!("answered")),
        m("c1-r1", "text", json!("a reply, never queued")),
    ];
    let owed = owed_from(&scan);
    assert_eq!(owed, vec![("membrane::Chat:main:message:p1".to_string(), "are you there?".to_string())], "p1 waits; p2 is delivered; the reply is not queued");
}
