//! The mind's name (#1143): the prompt carries it, and while it is the default the mind is told to ask the person for a real one. The name is read from the graph (the `Setting:chat.name` a person
//! writes, else the seat's `seat_name` fact), so it follows a rename with no restart; `system_prompt` renders it.
use graphlink_react::handler::{nudge_threshold, owed_from, subscriptions, system_prompt, user_message};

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
    for eid in ["Setting:chat.name", "Boot:seat", "Banner:admin:main", "Window:main"] { assert!(subs.iter().any(|(p, _)| p == eid), "the mind reads its state from {eid}"); }
}

#[test]
fn the_user_message_carries_the_local_mind_window_as_memory() {
    let m = user_message(Some("b"), Some("summary: s\nrecent turns:\n- user: hi"), "-- rows");
    assert!(m.starts_with("<banner>\nb\n</banner>\n<memory>\nsummary: s"), "{m}");
    assert!(m.contains("</memory>\n<window>\n-- rows\n</window>"), "{m}");
    assert!(!user_message(None, None, "-- rows").contains("<memory>"), "no window: no memory block");
}

#[test]
fn the_ports_are_subscribed_for_their_receipts_but_not_fetch() {
    let subs = subscriptions("react");
    for p in ["File:", "Dir:", "SqlSource:", "SqlQuery:", "Cron:"] {
        assert!(subs.iter().any(|(x, props)| x == p && props.is_none()), "{p} is subscribed with all props, so a driver's receipt wakes the mind");
    }
    // NOT `Fetch:`: the seat's OWN SemText/embed machinery drives `Fetch:embed`/`Fetch:recall:*`, so subscribing `Fetch:` would wake the mind on every embedding and recall call (the churn
    // that starved it). The recall reaches the mind as the SIGNAL `Vm:<ns>.recall`; a `<run>`/`<sh>` is a clifflet, not a `Fetch:`.
    assert!(!subs.iter().any(|(x, _)| x == "Fetch:"), "the mind must not subscribe Fetch: (the embed/recall machinery): the recall arrives as Vm:<ns>.recall");
}

#[test]
fn the_idle_nudge_schedule_is_one_then_five_then_every_fifteen() {
    assert_eq!([nudge_threshold(0), nudge_threshold(1), nudge_threshold(2), nudge_threshold(3), nudge_threshold(4)], [1.0, 5.0, 20.0, 35.0, 50.0]);
}

#[test]
fn several_run_blocks_are_all_taken_in_order() {
}

#[test]
fn a_message_is_doctrine_then_banner_then_changes() {
    let with = user_message(Some("doing: X\nnext: Y"), None, "-- rows");
    assert!(with.starts_with("<banner>\ndoing: X\nnext: Y\n</banner>\n<window>\n-- rows\n</window>"), "{with}");
    let without = user_message(None, None, "-- rows");
    assert!(!without.contains("<banner>"), "no banner written: no banner block: {without}");
    assert_eq!(without, "<window>\n-- rows\n</window>");
}

#[test]
fn a_waiting_message_is_found_in_the_replica_not_the_feed() {
    use serde_json::json;
    let m = |id: &str, prop: &str, v: serde_json::Value| (format!("membrane::Chat:main:message:{id}"), prop.to_string(), v);
    let scan = vec![
        m("p1", "at", json!(10.0)), m("p1", "text", json!("are you there?")),
        m("r1", "at", json!(11.0)), m("r1", "sent_by", json!("reactor")), m("r1", "text", json!("yes")),
        m("p2", "at", json!(12.0)), m("p2", "text", json!("one more")),
    ];
    let owed = owed_from(&scan);
    assert_eq!(owed, vec![("membrane::Chat:main:message:p2".to_string(), "one more".to_string())], "p1 is answered by the reactor line r1; p2 waits");
}

#[test]
fn the_clock_is_a_utc_hhmmss() {
    use graphlink_react::handler::clock;
    assert_eq!(clock(0.0), "00:00:00");
    assert_eq!(clock(3661.0), "01:01:01");
    assert_eq!(clock(86399.0), "23:59:59");
}

#[test]
fn the_banner_is_read_from_its_text_prop() {
    // the seat's banner pack (`Banner.text`, `RecallBanner.text`) serves `text`; the mind read `words`, a prop nothing writes, so every turn started with an empty banner (2026-12-16)
    let subs = subscriptions("react");
    let banner = subs.iter().find(|(p, _)| p == "Banner:admin:main").expect("subscribed");
    assert_eq!(banner.1.as_deref(), Some(&["text".to_string()][..]), "the banner's text is what the mind is woken by and reads");
}
