//! The connector-peer protocol (docs/claude-peer.md, docs/anthropic-peer.md, docs/openai-peer.md), as pure build/parse. A model call that would have gone to a server by `curl`
//! goes to a connector peer (graphlink-claude, -anthropic, -openai) instead: the call's body (the OpenAI chat body the reactor builds) becomes the nodes the connector reads --
//! one `membrane::LlmMsg:<rid>:<i>` per message (`role`, `content`), one `membrane::LlmTool:<rid>:<i>` per tool (`spec`, the OpenAI function spec) and the
//! `membrane::LlmRequest:<rid>` (`messages` and `tools`, the id lists, written together) -- and the connector's answer nodes (`<ns>::Reply:<rid>`, `<ns>::Chunk:<rid>:<k>`) become
//! the lines of the stream the reactor already reads, so nothing after the call changes. `rid` is `<turn>-<round>`: the connector keeps one child per turn and hands a round's tool
//! results to the child's held calls.
use serde_json::{json, Value as J};

/// One write: `(node id, prop, value)`.
pub type Write = (String, String, J);

/// What a request writes, in two groups to send as two frames, in this order: the message and tool nodes, then the request node (its `messages` and `tools`, together, are what the
/// connector acts on, so it never scans a half-built request). Ids are per round (`<rid>`), so a round's nodes are the round's own and are retired with it.
pub fn request_writes(rid: &str, body: &J) -> (Vec<Write>, Vec<Write>) {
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
    let trigger = vec![(req.clone(), "messages".to_string(), json!(msg_ids)), (req, "tools".to_string(), json!(tool_ids))];
    (pre, trigger)
}

/// Every node of a request, to retire when its answer was taken.
pub fn request_nodes(pre: &[Write], trigger: &[Write]) -> Vec<String> {
    let mut ids: Vec<String> = pre.iter().chain(trigger.iter()).map(|w| w.0.clone()).collect();
    ids.dedup();
    ids.sort();
    ids.dedup();
    ids
}

/// What the connector said so far.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// no `Reply` yet, or its `state` is still `running`
    Running,
    /// the lines of the stream: `data:` payloads, `[DONE]`, the status mark (`glstatus:`) and nothing else
    Done(Vec<String>),
    /// the connector's `error` or `aborted`; the reactor reads it as a server error
    Failed(String),
}

fn data(v: J) -> String { format!("data: {v}") }

/// The reply's props (`state`, `chunks`, `finish`, `tool_calls`, `usage`, `error`) and the chunk texts (by `k`) as the lines of a chat-completions stream. `state` is written last by the
/// connector, so a chunk that is not here yet while the state says done is a chunk still on its way: `Running`.
pub fn answer(prop: &dyn Fn(&str) -> Option<J>, chunk: &dyn Fn(u64) -> Option<String>) -> Answer {
    let state = prop("state").and_then(|v| v.as_str().map(str::to_string));
    match state.as_deref() {
        None | Some("running") => return Answer::Running,
        Some("done") => {}
        Some(other) => return Answer::Failed(prop("error").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| format!("the connector's reply is {other}"))),
    }
    let n = prop("chunks").and_then(|v| v.as_u64()).unwrap_or(0);
    let mut text = String::new();
    for k in 0..n { match chunk(k) { Some(t) => text.push_str(&t), None => return Answer::Running } }
    let calls = prop("tool_calls").and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let mut lines = Vec::new();
    if !text.is_empty() { lines.push(data(json!({"choices": [{"delta": {"content": text}}]}))); }
    for (i, c) in calls.iter().enumerate() {
        let args = match &c["arguments"] { J::String(s) => s.clone(), J::Null => "{}".to_string(), other => other.to_string() };
        lines.push(data(json!({"choices": [{"delta": {"tool_calls": [{"index": i, "id": format!("call_{i}"), "type": "function", "function": {"name": c["name"], "arguments": args}}]}}]})));
    }
    let finish = match prop("finish").and_then(|v| v.as_str().map(str::to_string)).as_deref() {
        Some("tool_calls") => "tool_calls",
        Some("length") => "length",
        _ => if calls.is_empty() { "stop" } else { "tool_calls" },
    };
    lines.push(data(json!({"choices": [{"delta": {}, "finish_reason": finish}]})));
    lines.push("data: [DONE]".to_string());
    lines.push(format!("{}200", crate::http::STATUS_MARK));
    Answer::Done(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Stream;

    fn body() -> J {
        json!({"model": "m", "stream": true,
               "messages": [{"role": "system", "content": "sys"}, {"role": "user", "content": "hi"},
                            {"role": "assistant", "content": "", "tool_calls": [{"id": "c", "type": "function", "function": {"name": "run_cliff", "arguments": "{}"}}]},
                            {"role": "tool", "tool_call_id": "c", "content": "42"}],
               "tools": [{"type": "function", "function": {"name": "run_cliff", "description": "d", "parameters": {"type": "object"}}}]})
    }

    #[test]
    fn a_request_writes_the_messages_and_tools_then_the_request_with_both_lists() {
        let (pre, trigger) = request_writes("t1-2", &body());
        let get = |e: &str, p: &str| pre.iter().find(|w| w.0 == e && w.1 == p).map(|w| w.2.clone());
        assert_eq!(get("membrane::LlmMsg:t1-2:0", "role"), Some(json!("system")));
        assert_eq!(get("membrane::LlmMsg:t1-2:1", "content"), Some(json!("hi")));
        assert_eq!(get("membrane::LlmMsg:t1-2:2", "content"), Some(json!("")), "an assistant message with only tool calls says it with an empty text");
        assert_eq!(get("membrane::LlmMsg:t1-2:3", "role"), Some(json!("tool")));
        assert_eq!(get("membrane::LlmMsg:t1-2:3", "content"), Some(json!("42")));
        let spec = get("membrane::LlmTool:t1-2:0", "spec").unwrap();
        assert_eq!(spec["function"]["name"], "run_cliff", "the spec is the OpenAI function spec: the claude connector's MCP shim reads `function`");
        assert!(trigger.iter().all(|w| w.0 == "membrane::LlmRequest:t1-2"));
        let msgs = trigger.iter().find(|w| w.1 == "messages").unwrap().2.as_array().unwrap().clone();
        assert_eq!(msgs.len(), 4);
        assert_eq!(msgs[3], json!("membrane::LlmMsg:t1-2:3"));
        assert_eq!(trigger.iter().find(|w| w.1 == "tools").unwrap().2, json!(["membrane::LlmTool:t1-2:0"]));
        let nodes = request_nodes(&pre, &trigger);
        assert_eq!(nodes.len(), 6, "four messages, one tool, one request: {nodes:?}");
    }

    #[test]
    fn a_running_reply_is_running_and_so_is_a_done_one_whose_chunk_has_not_come() {
        assert_eq!(answer(&|_| None, &|_| None), Answer::Running);
        assert_eq!(answer(&|p| (p == "state").then(|| json!("running")), &|_| None), Answer::Running);
        let props = |p: &str| match p { "state" => Some(json!("done")), "chunks" => Some(json!(2)), _ => None };
        assert_eq!(answer(&props, &|k| (k == 0).then(|| "he".to_string())), Answer::Running);
    }

    #[test]
    fn a_done_reply_is_the_stream_the_reactor_already_reads() {
        let props = |p: &str| match p { "state" => Some(json!("done")), "chunks" => Some(json!(2)), "finish" => Some(json!("stop")), _ => None };
        let Answer::Done(lines) = answer(&props, &|k| Some(["he", "llo"][k as usize].to_string())) else { panic!("done") };
        let mut s = Stream::default();
        for l in &lines { if let Some(d) = l.strip_prefix("data:") { s.feed(d).unwrap(); } }
        assert_eq!(s.text, "hello");
        assert!(s.done);
        assert_eq!(s.finish.as_deref(), Some("stop"));
        assert!(lines.last().unwrap().starts_with(crate::http::STATUS_MARK) && lines.last().unwrap().ends_with("200"));
    }

    #[test]
    fn tool_calls_come_out_as_the_streams_calls_with_their_arguments() {
        let props = |p: &str| match p {
            "state" => Some(json!("done")), "chunks" => Some(json!(0)), "finish" => Some(json!("tool_calls")),
            "tool_calls" => Some(json!([{"name": "run_cliff", "arguments": {"code": "1+1"}}])), _ => None };
        let Answer::Done(lines) = answer(&props, &|_| None) else { panic!("done") };
        let mut s = Stream::default();
        for l in &lines { if let Some(d) = l.strip_prefix("data:") { s.feed(d).unwrap(); } }
        assert_eq!(s.calls().unwrap(), vec![json!({"name": "run_cliff", "arguments": {"code": "1+1"}})]);
        assert_eq!(s.finish.as_deref(), Some("tool_calls"));
    }

    #[test]
    fn an_error_or_aborted_reply_fails_with_what_the_connector_said() {
        let props = |p: &str| match p { "state" => Some(json!("error")), "error" => Some(json!("the claude child ended")), _ => None };
        assert_eq!(answer(&props, &|_| None), Answer::Failed("the claude child ended".into()));
        assert!(matches!(answer(&|p| (p == "state").then(|| json!("aborted")), &|_| None), Answer::Failed(_)));
    }
}
