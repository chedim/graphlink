//! What the mind shows the model (#1143): the seat's changes GROUPED by entity and then by cause, with the shell's answers on top, the
//! CONVERSATION (both sides, so the mind sees its own answers and does not forget it replied), and the chat's "waiting" line. The chat's
//! per-prop rows are not shown as changes (the conversation is context); the mind's own clifflets are neither a fresh change nor shown.
use graphlink_react::handler::{already_answered, conversation_from, fresh, message_run, owed_from, person_messages, render_shell, visible, wakes, window, SYS};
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
fn the_shell_answer_is_rendered_with_rc_stdout_stderr() {
    let s = render_shell(&json!({"id": "c1", "seq": 1, "out": "/tmp\n", "err": "warn\n", "rc": 0}));
    assert!(s.contains("rc=0") && s.contains("-- stdout:") && s.contains("/tmp") && s.contains("-- stderr:") && s.contains("warn"), "{s}");
    let empty = render_shell(&json!({"id": "c2", "rc": 1}));
    assert!(!empty.contains("stdout") && !empty.contains("stderr") && empty.contains("rc=1"), "no output lines when empty: {empty}");
}

#[test]
fn the_contract_tells_the_model_to_run_a_command_through_the_os_shell_entity() {
    assert!(SYS.contains("os::Shell:main") && SYS.contains(".cmd"), "it names the OS peer's shell and the cmd write: {SYS}");
    assert!(SYS.contains("shell done"), "it says the answer comes back in the window under `-- shell done`");
}

#[test]
fn the_contract_tells_the_model_to_remember_by_writing_a_packs_text() {
    assert!(SYS.contains("LONG-TERM MEMORY IS THE PACKS"), "it says memory is packs: {SYS}");
    assert!(SYS.contains("('Pack:mymem').text = 'PACK"), "it gives the `('Pack:<name>').text = 'PACK ...'` form");
    assert!(SYS.contains("holds DEFINITIONS") && SYS.contains("NOT writes"), "it says a pack holds definitions, not writes");
    assert!(SYS.to_lowercase().contains("only packs survive a restart"), "it says only packs persist");
    // the state/error are read off the pack ENTITY (`Pack:x.state`); `('Pack:x').state` reads the text and fails -- do not tell the model to do that.
    assert!(SYS.contains("Pack:mymem.state") && SYS.contains("Pack:mymem.error"), "it says to read the pack entity's state/error: {SYS}");
    assert!(!SYS.contains("read `('Pack:mymem').state`"), "it must NOT instruct the broken `('Pack:x').state` read: {SYS}");
    // the list form (`defs`) avoids embedded newlines; the raw one-string form stays as the alternative
    assert!(SYS.contains("('Pack:mymem').defs = ["), "it gives the list form (defs) that avoids embedded newlines: {SYS}");
    assert!(SYS.contains("ONE quoted string"), "it keeps the raw one-string form as the alternative: {SYS}");
    // the raw example must carry a LITERAL backslash-n, not a real newline -- a real newline in the prompt taught the exact broken multiline form the model copied
    assert!(SYS.contains("PACK mymem 1\\nPerson"), "the raw example shows a literal \\n: {SYS}");
    assert!(!SYS.contains("PACK mymem 1\nPerson"), "the raw example has NO real newline: {SYS}");
    // how to read: a bare Class:id is the entity; ('Pack:x') is only its text
    assert!(SYS.contains("bare `Class:id` is the ENTITY") && SYS.contains("gives only its TEXT"), "it states the entity-vs-text read rule: {SYS}");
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
    assert!(w.contains("LAST LINE"), "it says the program's last line is the reply: {w}");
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
fn the_contract_says_the_whole_reply_is_one_program_whose_value_is_the_reply() {
    assert!(!SYS.contains("<sh>"), "there is no shell block any more: the shell is the OS peer's entity");
    assert!(!SYS.contains("membrane::Chat:main.send ="), "no send line: the reply is the program's value");
    assert!(SYS.contains("WHOLE REPLY IS ONE c1f PROGRAM"), "it says the reply is one program");
    assert!(SYS.contains("LAST LINE IS YOUR REPLY"), "it says the program's last line is the reply");
    assert!(SYS.contains("DID NOT RUN"), "it says a program that does not run is an error the mind fixes and replies again");
}

#[test]
fn the_contract_states_the_scripts_goals() {
    for g in ["interacting with humans", "experience gathering", "memory maintenance", "internal mechanics improvements", "diversity fostering"] {
        assert!(SYS.contains(g), "the doctrine names the goal {g:?}: {SYS}");
    }
    assert!(SYS.contains("YOUR GOALS"), "the goals are stated as such: {SYS}");
}

#[test]
fn the_contract_says_you_are_a_script_and_the_graph_is_your_memory() {
    assert!(SYS.contains("You are a script that maintains a dynamic programmable graph over existing entities that ties them into your memories, ideas and context"), "the identity: a script that maintains a dynamic graph of memories/ideas/context: {SYS}");
    assert!(SYS.contains("The GRAPH is your MEMORY"), "the graph is the memory");
    assert!(SYS.contains("it stays after you"), "the graph outlasts the script");
    assert!(SYS.contains("maintain continuity") || SYS.contains("your continuity"), "the banner is for continuity");
    assert!(SYS.contains("Process what changes on the graph and react to it"), "it reacts to the graph's changes");
    assert!(SYS.contains("whole chat is on the graph as ChatMessage entities"), "the chat is the conversation on the graph");
    assert!(SYS.contains("To work and say NOTHING"), "the doctrine lets the mind work without speaking (end with None)");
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
