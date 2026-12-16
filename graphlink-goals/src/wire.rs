//! The wire of the Chat Completions API, the pure part: the body of a call built from the messages, and the accumulation
//! of the server's stream (server-sent events). Copied from graphlink-react; the goal turns use it unchanged.
use serde_json::{json, Map, Value as J};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Msg { pub role: String, pub content: String, pub tool_calls: Option<J> }

/// The body of one call. The API keeps nothing, so every call carries the whole history. Assistant calls get ids here,
/// `call_<message index>_<call index>`, and each `tool` message takes the next id not yet answered.
pub fn build_body(model: &str, msgs: &[Msg], specs: &[J], max_new: Option<u64>, reasoning: Option<&J>) -> Result<J, String> {
    let mut out: Vec<J> = Vec::new();
    let mut pending: std::collections::VecDeque<String> = Default::default();
    for (i, m) in msgs.iter().enumerate() {
        match m.role.as_str() {
            "tool" => {
                let Some(id) = pending.pop_front() else { return Err(format!("message {i} is a tool result and no tool call is waiting for one")) };
                out.push(json!({"role": "tool", "tool_call_id": id, "content": m.content}));
            }
            "assistant" if m.tool_calls.is_some() => {
                let mut calls = Vec::new();
                for (j, c) in m.tool_calls.as_ref().and_then(J::as_array).into_iter().flatten().enumerate() {
                    let f = &c["function"];
                    let Some(name) = f["name"].as_str() else { return Err(format!("message {i}: tool call {j} has no function name")) };
                    let args = match &f["arguments"] { J::String(s) => s.clone(), J::Null => "{}".to_string(), other => other.to_string() };
                    let id = format!("call_{i}_{j}");
                    pending.push_back(id.clone());
                    calls.push(json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}}));
                }
                out.push(json!({"role": "assistant", "content": m.content, "tool_calls": calls}));
            }
            role => out.push(json!({"role": role, "content": m.content})),
        }
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    body.insert("messages".into(), J::Array(out));
    body.insert("stream".into(), json!(true));
    body.insert("stream_options".into(), json!({"include_usage": true}));
    if !specs.is_empty() { body.insert("tools".into(), J::Array(specs.to_vec())); }
    if let Some(n) = max_new { body.insert("max_tokens".into(), json!(n)); }
    if let Some(r) = reasoning { body.insert("reasoning".into(), r.clone()); }
    Ok(J::Object(body))
}

pub fn usage_of(u: &J) -> Option<J> {
    let (prompt, cached, gen) = (u["prompt_tokens"].as_u64(), u["prompt_tokens_details"]["cached_tokens"].as_u64(), u["completion_tokens"].as_u64());
    let mut o = Map::new();
    if let Some(p) = prompt { o.insert("read".into(), json!(p.saturating_sub(cached.unwrap_or(0)))); }
    if let Some(c) = cached { o.insert("loaded".into(), json!(c)); }
    if let Some(g) = gen { o.insert("generated".into(), json!(g)); }
    if o.is_empty() { None } else { Some(J::Object(o)) }
}

/// What the server's stream has said so far.
#[derive(Default, Debug)]
pub struct Stream {
    pub text: String,
    calls: BTreeMap<u64, (String, String)>,
    pub finish: Option<String>,
    pub usage: Option<J>,
    pub done: bool,
}

impl Stream {
    /// One `data:` payload. An error object or a payload that is not JSON is an error.
    pub fn feed(&mut self, data: &str) -> Result<bool, String> {
        let data = data.trim();
        if data == "[DONE]" { self.done = true; return Ok(false); }
        let v: J = serde_json::from_str(data).map_err(|_| format!("the stream sent a line that is not JSON: {}", data.chars().take(200).collect::<String>()))?;
        if v.get("error").map(|e| !e.is_null()).unwrap_or(false) {
            let e = &v["error"];
            return Err(format!("the server's stream carried an error: {}", e["message"].as_str().map(String::from).unwrap_or_else(|| e.to_string())));
        }
        let mut grew = false;
        if let Some(c) = v["choices"].as_array().and_then(|a| a.first()) {
            if let Some(t) = c["delta"]["content"].as_str() { if !t.is_empty() { self.text.push_str(t); grew = true; } }
            for tc in c["delta"]["tool_calls"].as_array().into_iter().flatten() {
                let e = self.calls.entry(tc["index"].as_u64().unwrap_or(0)).or_default();
                if let Some(n) = tc["function"]["name"].as_str() { e.0.push_str(n); }
                if let Some(a) = tc["function"]["arguments"].as_str() { e.1.push_str(a); }
            }
            if let Some(f) = c["finish_reason"].as_str() { self.finish = Some(f.to_string()); }
        }
        if v["usage"].is_object() { if let Some(u) = usage_of(&v["usage"]) { self.usage = Some(u); } }
        Ok(grew)
    }

    /// The calls as `[{name, arguments}]` with the arguments as a JSON value; arguments that are not JSON stay a call with `bad` set (the reason).
    pub fn calls(&self) -> Result<Vec<J>, String> {
        Ok(self.calls.values().map(|(name, args)| {
            if args.trim().is_empty() { return json!({"name": name, "arguments": {}}); }
            match serde_json::from_str::<J>(args) {
                Ok(arguments) => json!({"name": name, "arguments": arguments}),
                // a cut or malformed call is still a call: it says what was wrong (`bad`), so the model is told and sends it again
                Err(_) => json!({"name": name, "arguments": {}, "bad": format!("the arguments of the call to {name} are not JSON (the output was cut or malformed): {}", args.chars().take(200).collect::<String>())}),
            }
        }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_whose_arguments_are_cut_is_still_a_call_that_says_so() {
        // 2026-12-16: a long write cut mid-argument failed the whole model call and the task with it; now the call is kept with the reason and the model is told, so it can send it again
        let mut s = Stream::default();
        s.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"entity_write","arguments":"{\"spec\":\"Pack:X\",\"value\":\"PACK x\nab"}}]},"finish_reason":"length"}]}"#).unwrap();
        let calls = s.calls().expect("a cut call is not an error of the whole call");
        assert_eq!(calls[0]["name"], "entity_write");
        assert!(calls[0]["bad"].as_str().unwrap().contains("not JSON"), "{}", calls[0]);
        assert_eq!(calls[0]["arguments"], json!({}));
    }

    #[test]
    fn a_stream_accumulates_text_and_a_call() {
        let mut s = Stream::default();
        s.feed(r#"{"choices":[{"delta":{"content":"hel"}}]}"#).unwrap();
        s.feed(r#"{"choices":[{"delta":{"content":"lo","tool_calls":[{"index":0,"function":{"name":"entity_read","arguments":"{\"spec\":"}}]}}]}"#).unwrap();
        s.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Note:1\"}"}}]},"finish_reason":"tool_calls"}]}"#).unwrap();
        s.feed("[DONE]").unwrap();
        assert_eq!(s.text, "hello");
        assert!(s.done);
        let calls = s.calls().unwrap();
        assert_eq!(calls[0]["name"], "entity_read");
        assert_eq!(calls[0]["arguments"]["spec"], "Note:1");
    }

    #[test]
    fn a_tool_result_answers_the_call_before_it() {
        let msgs = vec![
            Msg { role: "assistant".into(), content: String::new(), tool_calls: Some(json!([{"function": {"name": "entity_read", "arguments": {"spec": "X:1"}}}])) },
            Msg { role: "tool".into(), content: "the index".into(), tool_calls: None },
        ];
        let b = build_body("m", &msgs, &[], None, None).unwrap();
        assert_eq!(b["messages"][1]["tool_call_id"], "call_0_0");
    }
}
