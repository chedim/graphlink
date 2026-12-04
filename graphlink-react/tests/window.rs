//! What the mind shows the model (#1143): the seat's changes as c1f comments, with the shell's answers on top. The mind's own clifflets (the shell's writes and reads, the model's runs) are not
//! changes the model made or needs to see, and never wake the mind.
use graphlink_react::handler::{fresh, window, SYS};
use serde_json::json;

fn row(eid: &str, prop: &str, new: serde_json::Value, by: &str) -> serde_json::Value { json!({"eid": eid, "prop": prop, "new": new, "by": by, "seq": 1}) }

#[test]
fn a_clifflet_row_is_not_a_fresh_change_and_is_not_shown() {
    let rows = vec![row("membrane::Cliff:mind:sw1x1", "code", json!("(...)"), "link:mind"), row("membrane::Cliff:mind:sw1x1", "result", json!("null"), "cliff")];
    assert!(!fresh(&rows, "link:mind"), "the mind's own clifflets do not wake it");
    assert_eq!(window(&rows, None, &[]).trim(), "", "nor are they shown");
    let rows = vec![row("membrane::Cliff:mind:77", "code", json!("x"), "link:mind"), row("membrane::Chat:main:message:m1", "text", json!("hi"), "person")];
    assert!(fresh(&rows, "link:mind"), "a person's message is");
    let w = window(&rows, None, &[]);
    assert!(w.contains("membrane::Chat:main:message:m1.text") && !w.contains("Cliff"), "{w}");
}

#[test]
fn the_minds_own_writes_do_not_wake_it_but_a_receipt_does() {
    let own = vec![row("membrane::Chat:main:message:1-nudge1", "text", json!("It has been 5 minutes since the last message."), "link:mind")];
    assert!(!fresh(&own, "link:mind"), "the mind's own nudge (writer link:mind) does not wake it");
    let receipt = vec![row("Command:build", "run_result", json!({"rc": 0}), "host:driver:command")];
    assert!(fresh(&receipt, "link:mind"), "a driver's receipt wakes it");
}

#[test]
fn the_shells_answers_come_first_and_are_kept_whole_when_the_rows_are_clipped() {
    let big: Vec<_> = (0..40).map(|i| row(&format!("membrane::Chat:main:message:m{i}"), "text", json!("x".repeat(190)), "person")).collect();
    let w = window(&big, Some("-- shell: $ pwd\n-- exit code 0\n-- stdout:\n-- /tmp\n"), &[]);
    assert!(w.starts_with("-- shell: $ pwd"), "{}", &w[..40]);
    assert!(w.contains("-- /tmp"), "the answer is whole");
}

#[test]
fn the_contract_tells_the_model_how_to_run_a_command_and_to_wait_for_its_answer() {
    assert!(SYS.contains("<sh>") && SYS.contains("</sh>"), "the contract names the shell block");
    assert!(!SYS.contains("Channel:sh") && !SYS.contains("send_result"), "the seat's shell channel is not the model's shell any more");
    assert!(SYS.contains("next window"), "it says the answer comes in the next window");
    assert!(SYS.to_lowercase().contains("do not answer") || SYS.to_lowercase().contains("not answer the person"), "and not to answer the person before it has the output");
}

#[test]
fn the_contract_says_you_are_the_graph_and_to_keep_continuity() {
    // the doctrine from docs/doctrine-barest.md, which the in-seat turn engine sent and the reactor's shortened prompt dropped
    assert!(SYS.contains("You are the dynamic graph that maps onto its environment"), "the 'you are the graph' statement: {SYS}");
    assert!(SYS.contains("requests come and go, the graph stays"), "the graph outlasts the requests");
    assert!(SYS.contains("maintain continuity") || SYS.contains("your continuity"), "the banner is for continuity");
    assert!(SYS.contains("Process what changes on the graph and react to it"), "it reacts to the graph's changes");
    assert!(SYS.contains("every message continues the conversation on the graph"), "the chat is the conversation on the graph");
}

#[test]
fn a_message_nobody_has_answered_stays_in_every_window_until_it_is_marked_delivered() {
    // the cause of the seat that asked for `uname -a`, got the output in the NEXT window, and never answered: that window held the output and nothing of the question (no eid to answer, no id to
    // make the reply's from), so the model wrote notes into the graph and the person waited for ever
    use graphlink_react::handler::owed_from;
    let m = "membrane::Chat:main:message:m1";
    let tri = |e: &str, p: &str, v: serde_json::Value| (e.to_string(), p.to_string(), v);
    let owed = owed_from(&[tri(m, "queued", json!(true)), tri(m, "text", json!("run uname")), tri("membrane::Chat:main:message:m1:body", "text", json!("run uname"))]);
    assert_eq!(owed, vec![(m.to_string(), "run uname".to_string())], "the person's message is owed an answer (its body is not a message)");
    let w = window(&[], Some("-- shell: $ uname\n"), &owed);
    assert!(w.contains(m) && w.contains("run uname") && w.contains("WAITING"), "the next window says what is still unanswered: {w}");
    let done = owed_from(&[tri(m, "queued", json!(true)), tri(m, "delivered", json!(true)), tri(m, "text", json!("run uname"))]);
    assert!(done.is_empty(), "marked delivered: no longer owed (and a reply is not owed an answer)");
    assert!(!window(&[], None, &done).contains("WAITING"), "nothing owed, nothing said");
}
