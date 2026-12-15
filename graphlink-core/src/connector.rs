//! A model call sent to a CONNECTOR PEER (graphlink-claude, -anthropic, -openai; docs/claude-peer.md, anthropic-peer.md, openai-peer.md), as pure build/parse. The program that wants a model (the
//! reactor, the goals module) turns the OpenAI chat body it would have sent by `curl` into the nodes the connector reads -- one `membrane::LlmMsg:<rid>:<i>` per message (`role`, `content`), one
//! `membrane::LlmTool:<rid>:<i>` per tool (`spec`, the OpenAI function spec) and the `membrane::LlmRequest:<rid>` (`server`: the connector's namespace; `messages` and `tools`: the id lists) --
//! and reads the connector's answer back. The answer reaches the caller through the SEAT, which does not relay one peer's nodes to another: the seat's pack `llm_peer` reads
//! `<ns>::Reply:<rid>` and its chunks and publishes ONE `answer` on the request, `{state, text, finish, tool_calls, error}`, absent until the connector's reply is whole.
//! `rid` is `<turn>-<round>`: the connector keeps one child per turn and hands a round's tool results to the child's held calls.
use serde_json::{json, Value as J};

/// One write: `(node id, prop, value)`.
pub type Write = (String, String, J);

/// What a request writes, in two groups to send as two frames, in this order: the message and tool nodes, then the request node (its `server`, `messages` and `tools`, together, are what the
/// connector acts on, so it never scans a half-built request). Ids are per round (`<rid>`), so a round's nodes are the round's own and are retired with it.
pub fn request_writes(rid: &str, server: &str, body: &J) -> (Vec<Write>, Vec<Write>) {
    let mut pre = Vec::new();
    let mut msg_ids = Vec::new();
    for (i, m) in body["messages"].as_array().into_iter().flatten().enumerate() {
        let eid = format!("membrane::LlmMsg:{rid}:{i}");
        pre.push((eid.clone(), "role".to_string(), json!(m["role"].as_str().unwrap_or(""))));
        // an assistant message that only called tools has no text; the connector wants a string
        pre.push((eid.clone(), "content".to_string(), json!(m["content"].as_str().unwrap_or(""))));
        msg_ids.push(eid);
    }
    let mut tool_ids = Vec::new();
    for (i, t) in body["tools"].as_array().into_iter().flatten().enumerate() {
        let eid = format!("membrane::LlmTool:{rid}:{i}");
        pre.push((eid.clone(), "spec".to_string(), t.clone()));
        tool_ids.push(eid);
    }
    let req = format!("membrane::LlmRequest:{rid}");
    let trigger = vec![(req.clone(), "server".to_string(), json!(server)), (req.clone(), "messages".to_string(), json!(msg_ids)), (req, "tools".to_string(), json!(tool_ids))];
    (pre, trigger)
}

/// Every node of a request, to retire when its answer was taken.
pub fn request_nodes(pre: &[Write], trigger: &[Write]) -> Vec<String> {
    let mut ids: Vec<String> = pre.iter().chain(trigger.iter()).map(|w| w.0.clone()).collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The node whose `answer` a request waits for.
pub fn request_node(rid: &str) -> String { format!("membrane::LlmRequest:{rid}") }

/// What the connector said.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// no answer yet (the seat's getter says nothing until the connector's reply is whole), or its `state` is still `running`
    Running,
    /// the text, the finish (`stop`, `tool_calls` or `length`) and the tool calls `[{name, arguments}]`
    Done { text: String, finish: String, calls: Vec<J> },
    /// the connector's `error`, or its reply was `aborted`
    Failed(String),
}

/// The seat's `answer` of a request (`membrane::LlmRequest:<rid>.answer`).
pub fn answer(a: Option<&J>) -> Answer {
    let Some(a) = a.filter(|a| a.is_object()) else { return Answer::Running };
    match a["state"].as_str() {
        None | Some("running") => return Answer::Running,
        Some("done") => {}
        Some(other) => return Answer::Failed(a["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the connector's reply is {other}"))),
    }
    let calls = a["tool_calls"].as_array().cloned().unwrap_or_default();
    let finish = match a["finish"].as_str() {
        Some("tool_calls") => "tool_calls",
        Some("length") => "length",
        _ => if calls.is_empty() { "stop" } else { "tool_calls" },
    };
    Answer::Done { text: a["text"].as_str().unwrap_or("").to_string(), finish: finish.to_string(), calls }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> J {
        json!({"model": "m", "stream": true,
               "messages": [{"role": "system", "content": "sys"}, {"role": "user", "content": "hi"},
                            {"role": "assistant", "content": "", "tool_calls": [{"id": "c", "type": "function", "function": {"name": "run_cliff", "arguments": "{}"}}]},
                            {"role": "tool", "tool_call_id": "c", "content": "42"}],
               "tools": [{"type": "function", "function": {"name": "run_cliff", "description": "d", "parameters": {"type": "object"}}}]})
    }

    #[test]
    fn a_request_writes_the_messages_and_tools_then_the_request_with_both_lists() {
        let (pre, trigger) = request_writes("t1-2", "claude", &body());
        let get = |e: &str, p: &str| pre.iter().find(|w| w.0 == e && w.1 == p).map(|w| w.2.clone());
        assert_eq!(get("membrane::LlmMsg:t1-2:0", "role"), Some(json!("system")));
        assert_eq!(get("membrane::LlmMsg:t1-2:1", "content"), Some(json!("hi")));
        assert_eq!(get("membrane::LlmMsg:t1-2:2", "content"), Some(json!("")), "an assistant message with only tool calls says it with an empty text");
        assert_eq!(get("membrane::LlmMsg:t1-2:3", "role"), Some(json!("tool")));
        assert_eq!(get("membrane::LlmMsg:t1-2:3", "content"), Some(json!("42")));
        let spec = get("membrane::LlmTool:t1-2:0", "spec").unwrap();
        assert_eq!(spec["function"]["name"], "run_cliff", "the spec is the OpenAI function spec: the claude connector's MCP shim reads `function`");
        assert!(trigger.iter().all(|w| w.0 == "membrane::LlmRequest:t1-2"));
        assert_eq!(trigger.iter().find(|w| w.1 == "server").unwrap().2, json!("claude"), "the request names the connector, for the seat to read its answer");
        let msgs = trigger.iter().find(|w| w.1 == "messages").unwrap().2.as_array().unwrap().clone();
        assert_eq!(msgs.len(), 4);
        assert_eq!(msgs[3], json!("membrane::LlmMsg:t1-2:3"));
        assert_eq!(trigger.iter().find(|w| w.1 == "tools").unwrap().2, json!(["membrane::LlmTool:t1-2:0"]));
        assert_eq!(request_nodes(&pre, &trigger).len(), 6, "four messages, one tool, one request");
        assert_eq!(request_node("t1-2"), "membrane::LlmRequest:t1-2");
    }

    #[test]
    fn no_answer_or_a_running_one_is_running() {
        assert_eq!(answer(None), Answer::Running);
        assert_eq!(answer(Some(&json!({"state": "running"}))), Answer::Running);
        assert_eq!(answer(Some(&J::Null)), Answer::Running);
    }

    #[test]
    fn a_done_answer_has_its_text_finish_and_calls() {
        assert_eq!(answer(Some(&json!({"state": "done", "text": "hello", "finish": "stop"}))), Answer::Done { text: "hello".into(), finish: "stop".into(), calls: vec![] });
        let a = answer(Some(&json!({"state": "done", "text": "", "tool_calls": [{"name": "run_cliff", "arguments": {"code": "1+1"}}]})));
        assert_eq!(a, Answer::Done { text: "".into(), finish: "tool_calls".into(), calls: vec![json!({"name": "run_cliff", "arguments": {"code": "1+1"}})] }, "calls without a finish are a tool_calls finish");
    }

    #[test]
    fn an_error_or_aborted_answer_fails_with_what_the_connector_said() {
        assert_eq!(answer(Some(&json!({"state": "error", "error": "the claude child ended"}))), Answer::Failed("the claude child ended".into()));
        assert!(matches!(answer(Some(&json!({"state": "aborted"}))), Answer::Failed(_)));
    }
}
