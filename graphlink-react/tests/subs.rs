//! What the mind subscribes to (#1143). The mind does NOT subscribe the chat: the notification is the UNCOVERED getter `Vm:<ns>.unprocessed` (the last
//! message as {eid, text, sent_by}), whose change the seat PUSHES as a SIGNAL (the signals channel). Subscribing that getter would COVER it (a read is a
//! subscription), so it would never signal -- the mind reacts to the signal, not to a cell. Besides the chat, only its own clifflets are subscribed.
use graphlink_react::handler::subscriptions;

#[test]
fn the_chat_is_not_subscribed_the_mind_gets_the_last_message_by_signal() {
    let subs = subscriptions("react");
    assert!(subs.iter().all(|(p, _)| !p.starts_with("membrane::Chat")), "the chat is NOT subscribed: the `Vm:react.unprocessed` getter's signal carries the last message");
}

#[test]
fn the_clifflets_of_the_mind_are_subscribed_for_their_answers() {
    let subs = subscriptions("react");
    let c = subs.iter().find(|(p, _)| p == "membrane::Cliff:react:").expect("its own clifflets");
    let props = c.1.as_deref().expect("by name, not all");
    for want in ["result", "error"] { assert!(props.iter().any(|p| p == want), "{want}"); }
    assert!(props.len() <= 3, "only what is read: {props:?}");
}
