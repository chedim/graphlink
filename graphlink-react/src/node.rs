//! The reactor's side of the connector protocol (graphlink-core `connector`): the connector's answer as the lines of a chat-completions stream, which is what the reactor already reads, so
//! nothing after a call changes whether a server or a connector answered it.
use graphlink_core::connector::Answer as Said;
pub use graphlink_core::connector::{request_node, request_nodes, request_writes, Write};
use serde_json::{json, Value as J};

/// What the connector said so far, as the reactor reads it.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Running,
    /// the lines of the stream: `data:` payloads, `[DONE]`, the status mark (`glstatus:`) and nothing else
    Done(Vec<String>),
    /// the connector's `error` or `aborted`; the reactor reads it as a server error
    Failed(String),
}

fn data(v: J) -> String { format!("data: {v}") }

/// The seat's `answer` of a request (`membrane::LlmRequest:<rid>.answer`) as the lines of a chat-completions stream.
pub fn answer(a: Option<&J>) -> Answer {
    match graphlink_core::connector::answer(a) {
        Said::Running => Answer::Running,
        Said::Failed(why) => Answer::Failed(why),
        Said::Done { text, finish, calls } => {
            let mut lines = Vec::new();
            if !text.is_empty() { lines.push(data(json!({"choices": [{"delta": {"content": text}}]}))); }
            for (i, c) in calls.iter().enumerate() {
                let args = match &c["arguments"] { J::String(s) => s.clone(), J::Null => "{}".to_string(), other => other.to_string() };
                lines.push(data(json!({"choices": [{"delta": {"tool_calls": [{"index": i, "id": format!("call_{i}"), "type": "function", "function": {"name": c["name"], "arguments": args}}]}}]})));
            }
            lines.push(data(json!({"choices": [{"delta": {}, "finish_reason": finish}]})));
            lines.push("data: [DONE]".to_string());
            lines.push(format!("{}200", crate::http::STATUS_MARK));
            Answer::Done(lines)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Stream;

    #[test]
    fn no_answer_or_a_running_one_is_running() {
        assert_eq!(answer(None), Answer::Running);
        assert_eq!(answer(Some(&json!({"state": "running"}))), Answer::Running);
    }

    #[test]
    fn a_done_answer_is_the_stream_the_reactor_already_reads() {
        let Answer::Done(lines) = answer(Some(&json!({"state": "done", "text": "hello", "finish": "stop"}))) else { panic!("done") };
        let mut s = Stream::default();
        for l in &lines { if let Some(d) = l.strip_prefix("data:") { s.feed(d).unwrap(); } }
        assert_eq!(s.text, "hello");
        assert!(s.done);
        assert_eq!(s.finish.as_deref(), Some("stop"));
        assert!(lines.last().unwrap().starts_with(crate::http::STATUS_MARK) && lines.last().unwrap().ends_with("200"));
    }

    #[test]
    fn tool_calls_come_out_as_the_streams_calls_with_their_arguments() {
        let Answer::Done(lines) = answer(Some(&json!({"state": "done", "text": "", "finish": "tool_calls", "tool_calls": [{"name": "run_cliff", "arguments": {"code": "1+1"}}]}))) else { panic!("done") };
        let mut s = Stream::default();
        for l in &lines { if let Some(d) = l.strip_prefix("data:") { s.feed(d).unwrap(); } }
        assert_eq!(s.calls().unwrap(), vec![json!({"name": "run_cliff", "arguments": {"code": "1+1"}})]);
        assert_eq!(s.finish.as_deref(), Some("tool_calls"));
    }

    #[test]
    fn a_failed_answer_is_a_failure() {
        assert_eq!(answer(Some(&json!({"state": "error", "error": "boom"}))), Answer::Failed("boom".into()));
    }
}
