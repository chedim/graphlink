//! A turn of many tool rounds can outgrow the model's context (operator 2026-12-16: "request (42943 tokens) exceeds the available context size (32768 tokens)": a goals turn read the whole
//! GoalState again and again, and every read stayed in the prompt). The peer does not give up: it reads the server's own two numbers, replaces the OLDEST tool results with a note until what is
//! left is estimated to fit with room to answer (half the context: tried, not decided), and asks again. The estimate is the server's own count (its tokens over our characters), not a constant.
use graphlink_react::handler::{compact_to_fit, parse_overflow};
use graphlink_react::wire::Msg;

const BODY: &str = r#"{"error":{"code":400,"message":"request (42943 tokens) exceeds the available context size (32768 tokens), try increasing it","type":"exceed_context_size_error","n_prompt_tokens":42943,"n_ctx":32768}}"#;

fn m(role: &str, n: usize) -> Msg { Msg { role: role.into(), content: "x".repeat(n), tool_calls: None } }

#[test]
fn the_two_numbers_are_read_from_the_servers_answer() {
    assert_eq!(parse_overflow(BODY), Some((42943, 32768)));
    assert_eq!(parse_overflow("{\"error\":{\"message\":\"request (7 tokens) exceeds the available context size (5 tokens), try increasing it\"}}"), Some((7, 5)));
    assert_eq!(parse_overflow("{\"error\":{\"message\":\"something else\"}}"), None);
    assert_eq!(parse_overflow(""), None);
}

#[test]
fn the_oldest_tool_results_go_first_and_never_the_system_or_the_person() {
    let mut v = vec![m("system", 1000), m("user", 1000), m("assistant", 100), m("tool", 20000), m("assistant", 100), m("tool", 20000), m("assistant", 100), m("tool", 20000)];
    let before: usize = v.iter().map(|x| x.content.len()).sum();
    assert!(compact_to_fit(&mut v, 42943, 32768), "something could be left out");
    assert!(v[3].content.contains("left out") && v[3].content.len() < 300, "the oldest result is a note now: {}", v[3].content.len());
    assert_eq!(v[0].content.len(), 1000); assert_eq!(v[1].content.len(), 1000);
    let after: usize = v.iter().map(|x| x.content.len()).sum();
    // the server counted 42943 tokens in `before` characters: what is left must be at most half the context
    assert!((after as f64) * 42943.0 / (before as f64) <= 32768.0 / 2.0 + 1.0, "fits with room to answer: {after} of {before}");
    assert!(v[7].content.len() == 20000 || v[5].content.contains("left out"), "the newest result is kept as long as the older ones are enough to free the room");
}

#[test]
fn nothing_left_to_leave_out_says_so_and_changes_nothing_more() {
    let mut v = vec![m("system", 90000), m("user", 90000), m("tool", 10)];
    assert!(!compact_to_fit(&mut v, 42943, 32768) || v[2].content.contains("left out"));
    let mut w = vec![m("system", 50), m("user", 50)];
    assert!(!compact_to_fit(&mut w, 42943, 32768), "no tool result: nothing to leave out");
    // a second call finds the notes already in and has nothing more to do
    let mut x = vec![m("system", 10), m("user", 10), m("tool", 90000)];
    assert!(compact_to_fit(&mut x, 42943, 32768)); assert!(!compact_to_fit(&mut x, 42943, 32768), "the notes are not left out again");
}
