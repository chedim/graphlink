//! The agents, their chats and their messages (the heart of graphlink-agent): a write starts a turn (one process of the runner), the output becomes messages, a follow-up resumes the session, a stop ends
//! the turn. The runner is a fake script that prints the JSON lines the real one does, so every test runs a real process and nothing is paid for.
use graphlink_agent::agents::{Agents, Bins, Node};
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("gl-agent-{tag}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&d).unwrap();
    d
}
/// a `claude` that prints what the real one prints; the message `slow` never ends, `boom` fails, anything else answers "done: <message>"
fn fake(d: &std::path::Path) -> String {
    let p = d.join("fakeclaude");
    std::fs::write(&p, r#"#!/bin/bash
sid="sess-$$"; msg=""
while [ $# -gt 0 ]; do case "$1" in --resume) sid="$2"; shift;; -p) msg="$2"; shift;; esac; shift; done
echo '{"type":"system","subtype":"init","session_id":"'$sid'"}'
if [ "$msg" = "slow" ]; then sleep 60; fi
if [ "$msg" = "boom" ]; then echo "it broke: no such thing" >&2; exit 3; fi
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"you said: '"$msg"'"}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"done: '"$msg"'","session_id":"'$sid'"}'
"#).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().to_string()
}
fn agents(d: &std::path::Path) -> Agents { Agents::new(Bins { claude: fake(d), opencode: "opencode".into() }) }
fn prop<'a>(nodes: &'a [Node], eid: &str, p: &str) -> Option<&'a J> { nodes.iter().find(|n| n.eid == eid).and_then(|n| n.props.iter().find(|(k, _)| k == p).map(|(_, v)| v)) }
fn until(a: &mut Agents, what: &str, ok: impl Fn(&[Node]) -> bool) -> Vec<Node> {
    let t = Instant::now();
    loop { a.poll(0.0); let n = a.nodes("agent"); if ok(&n) { return n; } assert!(t.elapsed() < Duration::from_secs(15), "never: {what}"); std::thread::sleep(Duration::from_millis(20)); }
}
fn start(a: &mut Agents, d: &std::path::Path, name: &str, text: &str) -> Option<String> { a.exec(name, "start", &json!({"runner": "claude", "repo": d.to_string_lossy(), "text": text}), 1.0) }

#[test]
fn a_start_makes_the_agent_a_chat_and_the_messages_of_the_turn() {
    let d = dir("a1"); let mut a = agents(&d);
    assert_eq!(start(&mut a, &d, "coder", "hello"), None, "accepted");
    let n = until(&mut a, "the chat is idle", |n| prop(n, "agent::Chat:coder:1", "status") == Some(&json!("idle")));
    assert_eq!(prop(&n, "agent::Agent:coder", "runner"), Some(&json!("claude")));
    assert_eq!(prop(&n, "agent::Agent:coder", "status"), Some(&json!("idle")));
    assert_eq!(prop(&n, "agent::Chat:coder:1", "last"), Some(&json!("done: hello")), "the turn's final words");
    assert!(prop(&n, "agent::Chat:coder:1", "session").and_then(J::as_str).unwrap().starts_with("sess-"), "the session the runner reported");
    assert_eq!(prop(&n, "agent::Message:coder:1:1", "role"), Some(&json!("user")));
    assert_eq!(prop(&n, "agent::Message:coder:1:1", "text"), Some(&json!("hello")), "what was asked is the first message");
    assert_eq!(prop(&n, "agent::Message:coder:1:2", "role"), Some(&json!("assistant")));
    assert_eq!(prop(&n, "agent::Message:coder:1:2", "text"), Some(&json!("you said: hello")));
}

#[test]
fn a_follow_up_resumes_the_same_session_and_adds_messages_to_the_same_chat() {
    let d = dir("a2"); let mut a = agents(&d);
    start(&mut a, &d, "coder", "one");
    let n = until(&mut a, "first turn", |n| prop(n, "agent::Chat:coder:1", "status") == Some(&json!("idle")));
    let sid = prop(&n, "agent::Chat:coder:1", "session").cloned().unwrap();
    assert_eq!(a.exec("coder", "send", &json!({"chat": 1, "text": "two"}), 2.0), None);
    let n = until(&mut a, "second turn", |n| prop(n, "agent::Chat:coder:1", "last") == Some(&json!("done: two")));
    assert_eq!(prop(&n, "agent::Chat:coder:1", "session"), Some(&sid), "the runner was asked to resume the session, so it is the same one");
    assert_eq!(prop(&n, "agent::Chat:coder:1", "turns"), Some(&json!(2)));
    assert_eq!(prop(&n, "agent::Message:coder:1:3", "text"), Some(&json!("two")), "the follow-up is the next message of the chat");
}

#[test]
fn a_stop_ends_a_turn_that_would_not_end_and_says_so() {
    let d = dir("a3"); let mut a = agents(&d);
    start(&mut a, &d, "coder", "slow");
    until(&mut a, "running", |n| prop(n, "agent::Chat:coder:1", "status") == Some(&json!("running")));
    assert_eq!(prop(&a.nodes("agent"), "agent::Agent:coder", "status"), Some(&json!("running")), "the agent is running while a chat is");
    assert_eq!(a.exec("coder", "stop", &json!({"chat": 1}), 3.0), None);
    let n = until(&mut a, "stopped", |n| prop(n, "agent::Chat:coder:1", "status") == Some(&json!("stopped")));
    assert_eq!(prop(&n, "agent::Agent:coder", "status"), Some(&json!("idle")), "nothing runs any more");
}

#[test]
fn a_runner_that_fails_leaves_a_failed_chat_with_what_it_said() {
    let d = dir("a4"); let mut a = agents(&d);
    start(&mut a, &d, "coder", "boom");
    let n = until(&mut a, "failed", |n| prop(n, "agent::Chat:coder:1", "status") == Some(&json!("failed")));
    let e = prop(&n, "agent::Chat:coder:1", "error").and_then(J::as_str).unwrap().to_string();
    assert!(e.contains("no such thing") && e.contains("3"), "its stderr and its exit code reach the reader: {e}");
}

#[test]
fn what_cannot_be_done_is_refused_in_words_and_nothing_starts() {
    let d = dir("a5"); let mut a = agents(&d);
    let why = |r: Option<String>| r.unwrap_or_else(|| panic!("was accepted"));
    assert!(why(a.exec("coder", "start", &json!({"runner": "vim", "repo": d.to_string_lossy(), "text": "x"}), 1.0)).contains("claude"));
    assert!(why(a.exec("coder", "start", &json!({"runner": "claude", "repo": "/no/such/folder", "text": "x"}), 1.0)).contains("/no/such/folder"));
    assert!(why(a.exec("coder", "start", &json!({"runner": "claude", "repo": d.to_string_lossy(), "text": "  "}), 1.0)).contains("text"));
    assert!(why(a.exec("coder", "send", &json!({"chat": 1, "text": "x"}), 1.0)).contains("no chat 1"), "a follow-up to a chat that is not there");
    assert!(why(a.exec("coder", "frobnicate", &json!(1), 1.0)).contains("start"), "an unknown verb names the known ones");
    assert!(a.nodes("agent").iter().all(|n| n.eid.contains("::Runner:")), "a refused write made no agent, chat or message");
    start(&mut a, &d, "coder", "slow");
    assert!(why(a.exec("coder", "send", &json!({"chat": 1, "text": "again"}), 1.0)).contains("running"), "one turn at a time in a chat");
    a.exec("coder", "stop", &json!({"chat": 1}), 1.0);
}

#[test]
fn the_peer_says_which_runners_it_can_start_even_before_any_agent_exists() {
    let d = dir("r1");
    let a = Agents::new(Bins { claude: fake(&d), opencode: "/no/such/opencode".into() });
    let n = a.nodes("agent");
    assert_eq!(prop(&n, "agent::Runner:claude", "found"), Some(&json!(true)));
    assert_eq!(prop(&n, "agent::Runner:opencode", "found"), Some(&json!(false)), "a program that is not there says so");
    assert_eq!(prop(&n, "agent::Runner:claude", "path").and_then(J::as_str), Some(fake(&d).as_str()));
    assert!(n.iter().all(|x| !x.eid.contains("::Agent:")), "no agent until one is started");
}
