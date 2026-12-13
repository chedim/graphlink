//! What the mind shows the model (#1143): the seat's changes GROUPED by entity and then by cause, with the shell's answers on top, the
//! CONVERSATION (both sides, so the mind sees its own answers and does not forget it replied), and the chat's "waiting" line. The chat's
//! per-prop rows are not shown as changes (the conversation is context); the mind's own clifflets are neither a fresh change nor shown.
use graphlink_react::handler::{tools, wrap_literal, already_answered, conversation_from, fresh, message_run, owed_from, person_messages, turn_cap_hit, turn_caps, visible, wakes, window, window_capped, SYS};
use serde_json::json;

fn row(eid: &str, prop: &str, new: serde_json::Value, by: &str) -> serde_json::Value { json!({"eid": eid, "prop": prop, "new": new, "by": by, "seq": 1}) }

#[test]
fn a_clifflet_row_is_not_a_fresh_change_and_is_not_shown() {
    let rows = vec![row("membrane::Cliff:mind:sw1x1", "code", json!("(...)"), "link:mind"), row("membrane::Cliff:mind:sw1x1", "result", json!("null"), "cliff")];
    assert!(!fresh(&rows, "link:mind"), "the mind's own clifflets do not wake it");
    assert_eq!(window(&rows, None, &[], &[]).trim(), "", "nor are they shown");
}

#[test]
fn the_changes_are_grouped_by_entity_then_by_cause() {
    let rows = vec![
        row("T:a", "x", json!(1), "w1"),
        row("T:a", "y", json!(2), "w1"),
        row("T:a", "z", json!(3), "w2"),
        row("T:b", "k", json!(9), "w1"),
    ];
    let w = window(&rows, None, &[], &[]);
    assert!(w.contains("-- T:a\n"), "an entity header: {w}");
    assert!(w.contains("--   by w1\n"), "a cause line: {w}");
    assert!(w.contains("--     x = 1\n") && w.contains("--     y = 2\n"), "the props under the cause: {w}");
    assert!(w.contains("--   by w2\n") && w.contains("--     z = 3\n"), "a second cause of the same entity: {w}");
    assert!(w.contains("-- T:b\n"), "the next entity: {w}");
    assert!(w.find("-- T:a\n").unwrap() < w.find("-- T:b\n").unwrap(), "entities keep first-seen order");
    assert!(w.find("--   by w1\n").unwrap() < w.find("--   by w2\n").unwrap(), "causes keep first-seen order");
}

#[test]
fn the_chat_is_the_conversation_both_sides_not_changed_rows() {
    // the chat's per-prop rows are dropped from the grouped changes (the conversation is shown instead)
    let rows = vec![row("membrane::Chat:main:message:m1", "text", json!("hi"), "person"), row("T:a", "x", json!(1), "w")];
    let vis = visible(&rows);
    assert_eq!(vis.len(), 1, "the chat row is dropped, the other kept: {vis:?}");
    assert_eq!(vis[0]["eid"], json!("T:a"));
    // the conversation keeps both sides, oldest first, `person` when sent_by is absent
    let m = |id: &str, p: &str, v: serde_json::Value| (format!("membrane::Chat:main:message:{id}"), p.to_string(), v);
    let scan = vec![
        m("p1", "at", json!(10.0)), m("p1", "text", json!("hello")),
        m("r1", "at", json!(11.0)), m("r1", "sent_by", json!("reactor")), m("r1", "text", json!("hi there")),
        m("p2", "at", json!(12.0)), m("p2", "text", json!("bye")),
    ];
    assert_eq!(conversation_from(&scan), vec![("person".to_string(), "hello".to_string()), ("reactor".to_string(), "hi there".to_string()), ("person".to_string(), "bye".to_string())]);
    let w = window(&[], None, &[], &conversation_from(&scan));
    assert!(w.contains("you: hi there"), "the mind sees its OWN lines (continuity): {w}");
    assert!(!w.contains("person: hello"), "the person's earlier messages are not shown (it could re-answer them): {w}");
    let w2 = window(&[], None, &[("e".into(), "what is 2+2?".into())], &conversation_from(&scan));
    assert!(w2.contains("message waiting: \"what is 2+2?\"") && w2.contains("PRIORITY -- THE CHAT"), "the chat is the priority in the one window: {w2}");
    assert!(!w2.contains("you: hi there"), "while a message waits the mind's own lines are NOT shown (it paraphrased them instead of answering): {w2}");
}

#[test]
fn a_reactor_message_carries_a_semtext_body_like_any_message() {
    let code = message_run("123-r4", "'Madrid.'", "clock");
    assert!(code.contains("membrane::Chat:main:message[id] = ChatMessage(text: 'Madrid.', sent_by: 'reactor'"), "the message entity: {code}");
    assert!(code.contains(":body = SemText(text: 'Madrid.')") && code.contains(":body.mention = True"), "the SemText body + mention (the mind's own words enter the field): {code}");
    assert!(code.contains(":time[id]:main = ChatLine") && code.contains("('Doorbell:chat').at = clock"), "its time row and the doorbell: {code}");
    assert!(code.contains("FOR p IN") && code.contains("message[id].prev = p") && code.contains("(p).next = 'membrane::Chat:main:message:' + id"), "the two-way list: the answer links back to the last message, so the recall's window walks through answers too: {code}");
}

#[test]
fn a_late_reactor_line_does_not_hide_a_newer_person_message_after_boot() {
    // A(10) closed by a reactor line(30); B(20) arrived while that answer was in flight, so the flat chat's `at` rule would also "close" B.
    // The reactor answers id-by-id: `person_messages` lists both, and the boot seed only covers the ones closed at boot.
    let m = |id: &str, p: &str, v: serde_json::Value| (format!("membrane::Chat:main:message:{id}"), p.to_string(), v);
    let scan = vec![
        m("a", "at", json!(10.0)), m("a", "text", json!("A")),
        m("b", "at", json!(20.0)), m("b", "text", json!("B")),
        m("r", "at", json!(30.0)), m("r", "sent_by", json!("reactor")), m("r", "text", json!("ans A")),
    ];
    let ids: Vec<String> = person_messages(&scan).into_iter().map(|(e, _, _)| e).collect();
    assert_eq!(ids, vec!["membrane::Chat:main:message:a".to_string(), "membrane::Chat:main:message:b".to_string()], "every person message is listed, oldest first");
    let seed = already_answered(&scan);
    assert!(seed.contains("membrane::Chat:main:message:a") && seed.contains("membrane::Chat:main:message:b"), "the boot seed closes what the newest reactor line precedes");
}

#[test]
fn the_contract_tells_the_model_to_run_a_process_not_a_shell() {
    assert!(SYS.contains("THERE IS NO SHELL"), "it says there is no shell: {SYS}");
    assert!(SYS.contains("os::Process:") && SYS.contains("spawn") && SYS.contains("argv"), "it launches a Process by argv: {SYS}");
    assert!(SYS.contains("never `sh -c`") && SYS.contains("never a shell string"), "it forbids a shell string: {SYS}");
    assert!(!SYS.contains("Command:shell"), "no shell port: {SYS}");
    assert!(SYS.contains("Help:c1f"), "it points to Help:c1f: {SYS}");
    assert!(SYS.contains("never state output you have not seen"), "it forbids guessing output: {SYS}");
}

#[test]
fn the_contract_tells_the_model_to_remember_by_writing_a_packs_text() {
    assert!(SYS.contains("TO REMEMBER"), "it says how to remember: {SYS}");
    assert!(SYS.contains("pack_write") && SYS.contains("pack_read"), "the memory tools are pack_write / pack_read: {SYS}");
    assert!(SYS.contains("DEFINITIONS"), "a pack's text is c1f definitions: {SYS}");
    assert!(SYS.contains("state is `error`"), "it fixes an errored pack: {SYS}");
}

#[test]
fn the_chat_is_the_priority_at_the_top_of_the_one_window() {
    let one = window(&[], None, &[("e1".to_string(), "only".to_string())], &[]);
    assert!(one.contains("PRIORITY -- THE CHAT") && one.contains("message waiting: \"only\""), "the waiting chat is the priority, at the top: {one}");
    // the chat block is FIRST: it precedes the changes
    let withchange = vec![row("T:a", "x", json!(1), "w")];
    let w = window(&withchange, None, &[("e1".to_string(), "hi".to_string())], &[]);
    assert!(w.find("PRIORITY -- THE CHAT").unwrap() < w.find("-- T:a").unwrap(), "the chat comes before the changes in the same window: {w}");
}

#[test]
fn the_waiting_chat_is_answered_by_the_program_value_not_a_removed_send_line() {
    // reply-as-program: the reply is the program's LAST LINE. The window must NOT teach the removed `Chat:main.send` setter or a `<run>` block
    // (a program that follows those builds no message -- the reply vanished and the person got nothing).
    let w = window(&[], None, &[("e1".to_string(), "hi".to_string())], &[]);
    assert!(w.contains("PRIORITY -- THE CHAT") && w.contains("message waiting"), "{w}");
    assert!(!w.contains("membrane::Chat:main.send ="), "no executable send-write in the window: {w}");
    assert!(!w.contains("<run>\n"), "no run block in the window: {w}");
    assert!(w.contains("FINAL assistant message"), "it says the final assistant message is the reply: {w}");
}

#[test]
fn the_minds_own_writes_do_not_wake_it_but_a_receipt_does() {
    let own = vec![row("membrane::Chat:main:message:1-nudge1", "text", json!("It has been 5 minutes since the last message."), "link:mind")];
    assert!(!fresh(&own, "link:mind"), "the mind's own nudge (writer link:mind) does not wake it");
    let receipt = vec![row("Command:build", "run_result", json!({"rc": 0}), "host:driver:command")];
    assert!(fresh(&receipt, "link:mind"), "a driver's receipt wakes it");
}

#[test]
fn the_minds_own_program_result_does_not_wake_it_but_a_real_change_does() {
    // the mind's own program result (a clifflet) and its own banner write (writer link:mind) are NOT a fresh change...
    let own_rows = vec![
        row("membrane::Cliff:mind:777", "result", json!("Still good -- nothing new from you."), "cliff"),
        row("Banner:admin:main", "words", json!("memo"), "link:mind"),
    ];
    assert!(!fresh(&own_rows, "link:mind"), "the mind's own result/write is not a fresh change");
    // ...so with nothing waiting, no shell answer and no beat, it does NOT wake on its own program result -- the boop that answered the same message again.
    assert!(!wakes(false, fresh(&own_rows, "link:mind"), false, false), "no wake on its own program result: no boop");
    // but each real reason wakes it
    assert!(wakes(true, false, false, false), "a waiting person message wakes it");
    assert!(wakes(false, fresh(&[row("Command:build", "run_result", json!({"rc": 0}), "host:driver:command")], "link:mind"), false, false), "a driver's receipt wakes it");
    assert!(wakes(false, false, true, false), "a shell answer wakes it");
    assert!(wakes(false, false, false, true), "a fresh beat wakes it");
}

#[test]
fn the_shells_answers_come_first_and_are_kept_whole_when_the_rows_are_clipped() {
    let big: Vec<_> = (0..60).map(|i| row(&format!("X:e{i}"), "text", json!("x".repeat(190)), "w")).collect();
    let w = window(&big, Some("-- shell: $ pwd\n-- exit code 0\n-- stdout:\n-- /tmp\n"), &[], &[]);
    assert!(w.starts_with("-- shell: $ pwd"), "{}", &w[..40]);
    assert!(w.contains("-- /tmp"), "the answer is whole");
}

#[test]
fn the_contract_says_the_reply_is_plain_text_not_a_program() {
    assert!(!SYS.contains("membrane::Chat:main.send ="), "no send line: {SYS}");
    assert!(!SYS.contains("WHOLE REPLY IS ONE c1f PROGRAM"), "the reply is NOT one c1f program any more: {SYS}");
    assert!(SYS.contains("ANSWER IN PLAIN TEXT"), "it says the reply is plain text: {SYS}");
    assert!(SYS.contains("NO tool call"), "the reply is the assistant message with no tool call: {SYS}");
}

#[test]
fn the_contract_states_the_scripts_goals() {
    for g in [
        "maintain and improve your connection with the user",
        "represent the user in cyberspace",
        "protect the user and their systems",
        "maintain and preserve a model of the user",
        "keep your scripts, packs and banner healthy",
        "never repeat the same reply",
    ] {
        assert!(SYS.contains(g), "the doctrine names the goal {g:?}: {SYS}");
    }
    assert!(SYS.contains("YOUR PURPOSE"), "the purpose is stated as such: {SYS}");
    assert!(SYS.contains("WORK MOSTLY AS A GOAL ORCHESTRATOR"), "the main turn is an orchestrator: {SYS}");
    assert!(SYS.contains("Do not run a multi-step task inline"), "it does not run the work inline: {SYS}");
    assert!(SYS.contains("SELF-MODIFYING SEMANTIC SYMBIONT"), "the identity: {SYS}");
    assert!(SYS.contains("never exfiltrate or expose their secrets"), "the protection bound: {SYS}");
    assert!(SYS.contains("ask before an irreversible or destructive action"), "the action bound: {SYS}");
    assert!(SYS.contains("model of the user is a first-class memory"), "the model of the user: {SYS}");
}

#[test]
fn the_contract_says_you_are_memo_and_the_graph_is_your_memory() {
    assert!(SYS.contains("You are Memo"), "the identity: {SYS}");
    assert!(SYS.to_lowercase().contains("the graph is your memory"), "the graph is the memory: {SYS}");
    assert!(SYS.contains("ACT THROUGH TOOLS"), "it acts through tools, not code: {SYS}");
    assert!(SYS.contains("entity_write") && SYS.contains("entity_read"), "it names the entity tools: {SYS}");
    assert!(SYS.contains("ChatMessage"), "the chat is on the graph: {SYS}");
}

#[test]
fn a_message_nobody_has_answered_stays_in_every_window_until_a_reply_follows() {
    let m = "membrane::Chat:main:message:m1";
    let tri = |e: &str, p: &str, v: serde_json::Value| (e.to_string(), p.to_string(), v);
    let owed = owed_from(&[tri(m, "at", json!(10.0)), tri(m, "text", json!("run uname"))]);
    assert_eq!(owed, vec![(m.to_string(), "run uname".to_string())], "a person's message with no reply after it is owed");
    let w = window(&[], Some("-- shell: $ uname\n"), &owed, &[]);
    assert!(w.contains("run uname") && w.to_lowercase().contains("waiting"), "the next window says what is still unanswered: {w}");
    let answered = owed_from(&[tri(m, "at", json!(10.0)), tri(m, "text", json!("run uname")), tri("membrane::Chat:main:message:r1", "at", json!(11.0)), tri("membrane::Chat:main:message:r1", "sent_by", json!("reactor"))]);
    assert!(answered.is_empty(), "a reply after it: no longer owed");
    assert!(!window(&[], None, &answered, &[]).to_lowercase().contains("waiting"), "nothing owed, nothing said");
    let after = owed_from(&[tri("membrane::Chat:main:message:r0", "at", json!(5.0)), tri("membrane::Chat:main:message:r0", "sent_by", json!("reactor")), tri(m, "at", json!(10.0)), tri(m, "text", json!("run uname"))]);
    assert_eq!(after, vec![(m.to_string(), "run uname".to_string())], "a person's later message is still owed");
}

#[test]
fn the_tool_set_is_reads_and_port_writes_plus_packs_no_scratch_entity_births() {
    let names: Vec<String> = tools().iter().filter_map(|t| t["function"]["name"].as_str().map(str::to_string)).collect();
    for n in ["entity_query", "entity_read", "entity_write", "pack_write", "pack_read"] { assert!(names.iter().any(|x| x == n), "has {n}: {names:?}"); }
    for n in ["entity_create", "entity_update", "entity_delete", "run_cliff"] { assert!(!names.iter().any(|x| x == n), "no {n} (no ad-hoc entity births): {names:?}"); }
    assert_eq!(names.len(), 5, "{names:?}");
}

#[test]
fn wrap_literal_escapes_quotes_backslashes_and_newlines() {
    assert_eq!(wrap_literal("a'b\\c\nd"), "'a\\'b\\\\c\\nd'");
}

#[test]
fn a_non_person_turn_gets_a_smaller_window() {
    let rows: Vec<serde_json::Value> = (0..10).map(|i| row(&format!("T:e{i}"), "x", json!(i), "w")).collect();
    let w = window_capped(&rows, None, &[], &[], 6, 4000);
    assert!(w.contains("-- T:e4\n") && !w.contains("-- T:e3\n"), "the newest 6 only: {w}");
    assert!(w.contains("and 4 earlier entities, not shown"), "{w}");
}

#[test]
fn the_doctrine_asks_for_short_chat_replies() {
    assert!(SYS.contains("BE BRIEF"), "{SYS}");
    assert!(SYS.contains("two short paragraphs"), "{SYS}");
    assert!(SYS.contains("no status or memory/pack inventories"), "{SYS}");
    assert_eq!(SYS.matches("Do not run a multi-step task inline").count(), 1, "the line is not duplicated");
}

#[test]
fn a_person_turn_stops_tools_at_eight_rounds_or_seventy_five_seconds() {
    assert_eq!(turn_caps("a person's message"), (8, 75.0));
    assert_eq!(turn_caps("a change on the graph"), (3, 30.0));
    let (rounds, secs) = turn_caps("a person's message");
    assert!(!turn_cap_hit(0, 1000.0, rounds, secs), "round 0 is free");
    assert!(!turn_cap_hit(7, 10.0, rounds, secs));
    assert!(turn_cap_hit(8, 10.0, rounds, secs), "the 8th round ends the tool loop");
    assert!(turn_cap_hit(1, 76.0, rounds, secs), "75 s ends the tool loop");
    let (rounds, secs) = turn_caps("a change on the graph");
    assert!(turn_cap_hit(3, 0.0, rounds, secs), "3 rounds for a non-person turn");
    assert!(turn_cap_hit(1, 31.0, rounds, secs), "30 s for a non-person turn");
}
