//! What the mind shows the model (#1143): the seat's changes as c1f comments, with the shell's answers on top. The mind's own clifflets (the shell's writes and reads, the model's runs) are not
//! changes the model made or needs to see, and never wake the mind.
use graphlink_react::handler::{fresh, window, SYS};
use serde_json::json;

fn row(eid: &str, prop: &str, new: serde_json::Value, by: &str) -> serde_json::Value { json!({"eid": eid, "prop": prop, "new": new, "by": by, "seq": 1}) }

#[test]
fn a_clifflet_row_is_not_a_fresh_change_and_is_not_shown() {
    let rows = vec![row("membrane::Cliff:mind:sw1x1", "code", json!("(...)"), "link:mind"), row("membrane::Cliff:mind:sw1x1", "result", json!("null"), "cliff")];
    assert!(!fresh(&rows), "the mind's own clifflets do not wake it");
    assert_eq!(window(&rows, None).trim(), "", "nor are they shown");
    let rows = vec![row("membrane::Cliff:mind:77", "code", json!("x"), "link:mind"), row("membrane::Chat:main:message:m1", "text", json!("hi"), "person")];
    assert!(fresh(&rows), "a person's message is");
    let w = window(&rows, None);
    assert!(w.contains("membrane::Chat:main:message:m1.text") && !w.contains("Cliff"), "{w}");
}

#[test]
fn the_shells_answers_come_first_and_are_kept_whole_when_the_rows_are_clipped() {
    let big: Vec<_> = (0..40).map(|i| row(&format!("membrane::Chat:main:message:m{i}"), "text", json!("x".repeat(190)), "person")).collect();
    let w = window(&big, Some("-- shell: $ pwd\n-- exit code 0\n-- stdout:\n-- /tmp\n"));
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
