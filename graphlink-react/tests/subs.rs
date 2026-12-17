//! What the mind subscribes to (#1143). The mind does NOT subscribe the chat: it subscribes its own `Vm:<ns>.unprocessed` (the last person message as {eid, text, sent_by} while it is
//! unanswered) and reacts to the CHANGE of that value, which its replica always holds; the getter's one-shot SIGNAL is still taken when it comes, but a message never depends on it.
//! Besides that, only its own clifflets are subscribed.
use graphlink_react::handler::subscriptions;

#[test]
fn the_chat_is_not_subscribed_the_mind_gets_the_last_message_by_its_unprocessed_value() {
    let subs = subscriptions("react");
    assert!(subs.iter().all(|(p, _)| !p.starts_with("membrane::Chat")), "the chat is NOT subscribed: the `Vm:react.unprocessed` value carries the last message");
}

#[test]
fn the_clifflets_of_the_mind_are_subscribed_for_their_answers() {
    let subs = subscriptions("react");
    let c = subs.iter().find(|(p, _)| p == "membrane::Cliff:react:").expect("its own clifflets");
    let props = c.1.as_deref().expect("by name, not all");
    for want in ["result", "error"] { assert!(props.iter().any(|p| p == want), "{want}"); }
    assert!(props.len() <= 3, "only what is read: {props:?}");
}
