//! How an agent runner is invoked and how its output becomes messages (the pure core of graphlink-agent). The fixtures are the runners' documented JSON lines (`claude -p --output-format stream-json
//! --verbose`); a real run of each is the check that they still say this.
use graphlink_agent::runner::{argv, parse_line, Event, Opts, Runner};

fn opts() -> Opts { Opts { runner: Runner::Claude, model: None, permission_mode: None, extra: vec![] } }

#[test]
fn a_first_claude_turn_is_print_mode_with_stream_json_and_no_session() {
    let a = argv(&opts(), "fix the build", None).unwrap();
    assert_eq!(a[0], "claude");
    assert!(a.windows(2).any(|w| w == ["-p", "fix the build"]), "the message is the print-mode prompt, one argv word, never a shell line: {a:?}");
    assert!(a.windows(2).any(|w| w == ["--output-format", "stream-json"]) && a.contains(&"--verbose".to_string()), "{a:?}");
    assert!(!a.contains(&"--resume".to_string()), "a first turn resumes nothing: {a:?}");
}

#[test]
fn a_follow_up_claude_turn_resumes_the_session_and_carries_the_options_the_owner_set() {
    let o = Opts { model: Some("opus".into()), permission_mode: Some("acceptEdits".into()), extra: vec!["--add-dir".into(), "../lib".into()], ..opts() };
    let a = argv(&o, "and the tests", Some("sess-1")).unwrap();
    assert!(a.windows(2).any(|w| w == ["--resume", "sess-1"]), "{a:?}");
    assert!(a.windows(2).any(|w| w == ["--model", "opus"]) && a.windows(2).any(|w| w == ["--permission-mode", "acceptEdits"]), "{a:?}");
    assert!(a.windows(2).any(|w| w == ["--add-dir", "../lib"]), "the extra words go through as they are: {a:?}");
}

#[test]
fn an_opencode_turn_is_run_with_json_events_and_a_session_when_there_is_one() {
    let o = Opts { runner: Runner::Opencode, ..opts() };
    let a = argv(&o, "hello", None).unwrap();
    assert_eq!(&a[..2], ["opencode", "run"]);
    assert!(a.windows(2).any(|w| w == ["--format", "json"]) && a.contains(&"hello".to_string()), "{a:?}");
    let b = argv(&o, "again", Some("ses_9")).unwrap();
    assert!(b.windows(2).any(|w| w == ["-s", "ses_9"]), "{b:?}");
}

#[test]
fn an_unknown_runner_name_is_refused_in_words() {
    assert!(Runner::parse("claude").is_ok() && Runner::parse("opencode").is_ok());
    assert!(Runner::parse("vim").unwrap_err().contains("claude") , "the refusal names what is known");
}

#[test]
fn claude_lines_become_a_session_messages_and_a_result() {
    let init = parse_line(Runner::Claude, r#"{"type":"system","subtype":"init","session_id":"sess-1","model":"m"}"#);
    assert_eq!(init, vec![Event::Session("sess-1".into())]);
    let a = parse_line(Runner::Claude, r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Looking."},{"type":"tool_use","name":"Read","input":{"file_path":"a.rs"}}]},"session_id":"sess-1"}"#);
    assert_eq!(a.len(), 2);
    assert_eq!(a[0], Event::Message { role: "assistant".into(), kind: "text".into(), text: "Looking.".into() });
    match &a[1] { Event::Message { role, kind, text } => { assert_eq!((role.as_str(), kind.as_str()), ("assistant", "tool_use")); assert!(text.contains("Read") && text.contains("a.rs"), "{text}"); } e => panic!("{e:?}") }
    let u = parse_line(Runner::Claude, r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"fn main() {}"}]}}"#);
    assert_eq!(u, vec![Event::Message { role: "user".into(), kind: "tool_result".into(), text: "fn main() {}".into() }]);
    let r = parse_line(Runner::Claude, r#"{"type":"result","subtype":"success","is_error":false,"result":"Done: built.","session_id":"sess-1"}"#);
    assert_eq!(r, vec![Event::Result { ok: true, text: "Done: built.".into() }]);
    let bad = parse_line(Runner::Claude, r#"{"type":"result","subtype":"error_max_turns","is_error":true,"session_id":"sess-1"}"#);
    assert!(matches!(&bad[0], Event::Result { ok: false, text } if text.contains("error_max_turns")), "{bad:?}");
}

#[test]
fn a_line_that_is_not_an_event_says_nothing_and_never_fails() {
    for l in ["", "   ", "not json at all", "{\"type\":\"unheard-of\"}", "[1,2]", "{\"type\":\"assistant\"}"] { assert!(parse_line(Runner::Claude, l).is_empty(), "{l:?}"); }
}

#[test]
fn a_real_claude_run_reads_as_one_session_one_message_and_a_good_result() {
    // tests/fixtures/claude_ok.jsonl: the lines `claude -p "reply with the word ok" --output-format stream-json --verbose` printed (2.1.347), trimmed to the lines that carry the chat
    let all: Vec<Event> = include_str!("fixtures/claude_ok.jsonl").lines().flat_map(|l| parse_line(Runner::Claude, l)).collect();
    assert!(matches!(&all[0], Event::Session(s) if s.len() > 8));
    assert_eq!(all[1], Event::Message { role: "assistant".into(), kind: "text".into(), text: "ok".into() });
    assert_eq!(all[2], Event::Result { ok: true, text: "ok".into() });
    assert_eq!(all.len(), 3);
}
