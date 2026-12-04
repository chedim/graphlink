//! What the mind subscribes to (#1143). A subscription makes the seat PUBLISH every prop of every node it covers as a cell, and a chat message never goes away, so its cells keep their slots for
//! ever: with no prop named, each message took a slot for every prop and getter it has (about twenty), and a table of 2048 slots was full after ~100 messages. The mind reads the chat from the
//! authored feed, never from those cells, and the feed shows it only the props it names: so it names the three the window needs.
use graphlink_react::handler::subscriptions;

#[test]
fn the_chat_is_subscribed_by_the_props_the_window_needs_only() {
    let subs = subscriptions("react");
    let chat = subs.iter().find(|(p, _)| p == "membrane::Chat:main:message").expect("the chat's messages");
    assert_eq!(chat.1.as_deref(), Some(&["at".to_string(), "text".to_string(), "sent_by".to_string(), "delivered".to_string(), "queued".to_string()][..]), "the window's props, `queued` for the owed check, and `at` for the idle nudge");
}

#[test]
fn the_clifflets_of_the_mind_are_subscribed_for_their_answers() {
    let subs = subscriptions("react");
    let c = subs.iter().find(|(p, _)| p == "membrane::Cliff:react:").expect("its own clifflets");
    let props = c.1.as_deref().expect("by name, not all");
    for want in ["result", "error"] { assert!(props.iter().any(|p| p == want), "{want}"); }
    assert!(props.len() <= 3, "only what is read: {props:?}");
}
