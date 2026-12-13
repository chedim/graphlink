//! The model and the door. A planner turn is one completion whose JSON reply the module applies; a worker turn is a
//! tool loop against the seat door's `/mcp` (entity/pack ops and `run_cliff`), up to `max_rounds`, whose last text is the
//! task's verdict. Both run inside the peer, on the OpenAI-compatible endpoint the owner names.
use crate::dsml;
use crate::http::{Ev, Run, STATUS_MARK};
use crate::wire::{build_body, Msg, Stream};
use serde_json::{json, Value as J};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

pub const WORKER_SYS: &str = "-- This is ONE goal WORKER turn (a task of a Goal), not a chat: do the task with the tools, to the end of this turn; several tool calls are fine. Do not plan other work and do not speak to the chat. There is no shell: the Process port is an ENTITY: entity_write {spec:'os::Process:<key>', prop:'spawn', value:{'id':'<new>','argv':['<program>','<arg>',...],'cwd':...,'timeout_s':...}}, then entity_read {spec:'os::Process:<key>', props:['status','running','rc','output','errors'], wait:30}; NEVER call os::Process(...) in run_cliff and never use sh -c/bash -lc (argv is literal). If a process is still running, end STUCK (a later task/read collects it), never a false DONE. Finish with ONE line: DONE <the receipt that proves it> / FAILED <what went wrong> / STUCK <what you need: a decision or other work> / SPLIT <the parts it needs>. A DONE without a receipt is not done.";

pub struct Provider {
    pub curl_bin: String,
    pub base_url: String,
    pub model: String,
    pub key: Option<String>,
    pub reasoning: Option<J>,
}

pub struct Door {
    pub curl_bin: String,
    pub url: String,
    pub token: Option<String>,
}

pub struct Reply { pub text: String, pub calls: Vec<J> }

impl Provider {
    fn url(&self) -> String { format!("{}/chat/completions", self.base_url.trim_end_matches('/')) }

    pub fn complete(&self, msgs: &[Msg], specs: &[J]) -> Result<Reply, String> {
        let body = build_body(&self.model, msgs, specs, None, self.reasoning.as_ref())?;
        let mut run = Run::spawn(&self.curl_bin, &self.url(), self.key.as_deref(), &body.to_string())?;
        let mut stream = Stream::default();
        let mut status: Option<u64> = None;
        let mut closed = 0;
        let mut tail = String::new();
        loop {
            match run.rx.recv_timeout(Duration::from_secs(320)) {
                Ok(Ev::Out(line)) => {
                    if let Some(data) = line.strip_prefix("data:") {
                        if stream.feed(data)? && stream.done { break; }
                    } else if let Some(code) = line.strip_prefix(STATUS_MARK) {
                        status = code.trim().parse().ok().filter(|c| *c != 0);
                    } else if !line.is_empty() && tail.len() < 4000 {
                        tail.push_str(&line); tail.push('\n');
                    }
                }
                Ok(Ev::Err(line)) => { if !line.trim().is_empty() { tail.push_str(&line); tail.push('\n'); } }
                Ok(Ev::Closed) => { closed += 1; if closed >= 2 { break; } }
                Err(_) => { run.term(); return Err("the model call timed out".into()); }
            }
        }
        let _ = run.child.wait();
        if let Some(c) = status { if c >= 400 { return Err(format!("the model endpoint answered HTTP {c}: {}", tail.chars().take(400).collect::<String>())); } }
        let (text, mut calls) = dsml::take(&stream.text);
        calls.extend(stream.calls()?);
        Ok(Reply { text: text.trim().to_string(), calls })
    }
}

impl Door {
    pub fn call(&self, tool: &str, args: &J) -> Result<String, String> {
        let name = args["name"].as_str().unwrap_or("");
        let (dname, dargs) = match tool {
            "pack_write" => ("entity_write", json!({"spec": format!("Pack:{name}"), "prop": "text", "value": args["text"].clone()})),
            "pack_read" => ("entity_read", json!({"spec": format!("Pack:{name}"), "props": ["state", "error"]})),
            other => (other, args.clone()),
        };
        let payload = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": dname, "arguments": dargs}}).to_string();
        let wait = dargs.get("wait").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let mut cmd = Command::new(&self.curl_bin);
        cmd.args(["-s", "--max-time", &((wait.max(0.0).ceil() as u64 + 20).max(60)).to_string(), "-H", "content-type: application/json"]);
        if let Some(t) = &self.token { cmd.args(["-H", &format!("authorization: Bearer {t}")]); }
        cmd.arg("--data-binary").arg("@-").arg(format!("{}/mcp", self.url.trim_end_matches('/')));
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("cannot start {}: {e}", self.curl_bin))?;
        { child.stdin.as_mut().ok_or("no stdin")?.write_all(payload.as_bytes()).map_err(|e| e.to_string())?; }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("the door call failed (curl {}): {}", out.status, String::from_utf8_lossy(&out.stderr).chars().take(300).collect::<String>()));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let jsonpart = text.split_once("\r\n\r\n").map(|x| x.1).unwrap_or(&text);
        let v: J = serde_json::from_str(jsonpart.trim()).map_err(|_| format!("the door answered something that is not JSON: {}", jsonpart.chars().take(200).collect::<String>()))?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) { return Ok(format!("error: {}", e["message"].as_str().unwrap_or(&e.to_string()))); }
        let body = v["result"]["content"].as_array().and_then(|a| a.first()).and_then(|c| c["text"].as_str()).unwrap_or("");
        Ok(if body.is_empty() { "(no result)".into() } else { body.to_string() })
    }
}

pub fn worker_tools() -> Vec<J> {
    let f = |name: &str, desc: &str, params: J| json!({"type": "function", "function": {"name": name, "description": desc, "parameters": params}});
    vec![
        f("entity_query", "List entities. q: kind:<Class>, kind!:<Class>, name~:<eid prefix>, last text~:<words> (joined with &); or a Cypher-shaped match. k = rows (default 20, max 100), offset = skip, count = only the number.", json!({"type": "object", "properties": {"q": {"type": "string"}, "k": {"type": "integer"}, "offset": {"type": "integer"}, "count": {"type": "boolean"}}})),
        f("entity_read", "Read an entity: no props = its index (class, properties, getters, setters); props = those values, one line each. wait (s) holds while a value is pending.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "array", "items": {"type": "string"}}, "max": {"type": "integer"}, "wait": {"type": "number"}}, "required": ["spec"]})),
        f("entity_write", "Set one property of an entity; what reacts runs (pack setters, or a port verb: Process spawn, File write, Fetch request, Sql run). wait (s) holds for the receipt; else read <prop>_result.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "prop": {"type": "string"}, "value": {}, "wait": {"type": "number"}}, "required": ["spec", "prop"]})),
        f("pack_write", "Write a pack: name + its c1f text (getters/setters = your lasting memory). Read the result's state/error; fix it if it did not load.", json!({"type": "object", "properties": {"name": {"type": "string"}, "text": {"type": "string"}}, "required": ["name", "text"]})),
        f("pack_read", "Read a pack's load state and error.", json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]})),
        f("entity_create", "Create an entity: spec + its properties (refused when it exists).", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "object"}}, "required": ["spec", "props"]})),
        f("entity_update", "Set several properties of an existing entity; the others stay.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "object"}}, "required": ["spec", "props"]})),
        f("entity_delete", "Remove an entity.", json!({"type": "object", "properties": {"spec": {"type": "string"}}, "required": ["spec"]})),
        f("run_cliff", "Run a c1f block: its last line is the value (or its writes).", json!({"type": "object", "properties": {"code": {"type": "string"}}, "required": ["code"]})),
    ]
}

pub const MAX_TOOL_ROUNDS: u32 = 8;

/// One worker turn: a tool loop on the door; the last text (no tool call) is the verdict.
pub fn worker_turn(provider: &Provider, door: &Door, prompt: &str, max_rounds: u32) -> Result<String, String> {
    let mut msgs = vec![
        Msg { role: "system".into(), content: WORKER_SYS.to_string(), tool_calls: None },
        Msg { role: "user".into(), content: prompt.to_string(), tool_calls: None },
    ];
    let specs = worker_tools();
    for _ in 0..max_rounds.max(1) {
        let reply = provider.complete(&msgs, &specs)?;
        if reply.calls.is_empty() { return Ok(reply.text); }
        let mut results = Vec::new();
        for c in &reply.calls {
            let name = c["name"].as_str().unwrap_or("");
            let result = door.call(name, &c["arguments"]).unwrap_or_else(|e| format!("error: {e}"));
            results.push(result);
        }
        let calls: Vec<J> = reply.calls.iter().map(|c| json!({"function": {"name": c["name"], "arguments": c["arguments"]}})).collect();
        msgs.push(Msg { role: "assistant".into(), content: reply.text, tool_calls: Some(J::Array(calls)) });
        for result in results { msgs.push(Msg { role: "tool".into(), content: result, tool_calls: None }); }
    }
    msgs.push(Msg { role: "user".into(), content: "Stop calling tools. Finish with ONE line: DONE <the receipt that proves it> / FAILED <what went wrong> / STUCK <what you need: a decision or other work> / SPLIT <the parts it needs>.".into(), tool_calls: None });
    match provider.complete(&msgs, &[]) {
        Ok(reply) if !reply.text.trim().is_empty() => Ok(reply.text),
        Ok(_) => Ok("STUCK the worker ended without a verdict".into()),
        Err(e) => Ok(format!("STUCK the worker could not finish: {e}")),
    }
}

/// One planner turn: one completion; a JSON reply may carry the plan and the verdict. The module applies the plan.
pub fn planner_turn(provider: &Provider, prompt: &str) -> Result<(Option<J>, String), String> {
    let msgs = vec![
        Msg { role: "system".into(), content: "You are a goal planner. Reply with ONE JSON object and nothing else.".into(), tool_calls: None },
        Msg { role: "user".into(), content: prompt.to_string(), tool_calls: None },
    ];
    let reply = provider.complete(&msgs, &[])?;
    let Some(v) = json_in(&reply.text) else { return Ok((None, reply.text)) };
    let plan = v.get("plan").filter(|p| !p.is_null()).cloned();
    let verdict = v.get("verdict").and_then(J::as_str).map(str::to_string).unwrap_or_else(|| "UNCHANGED no verdict".into());
    Ok((plan, verdict))
}

/// The first JSON object in a reply (a model may wrap it in a code fence or a sentence).
pub fn json_in(text: &str) -> Option<J> {
    let t = text.trim().trim_start_matches("```json").trim_start_matches("```").trim().trim_end_matches("```").trim();
    if let Ok(v) = serde_json::from_str::<J>(t) { return Some(v); }
    let start = t.find('{')?;
    let end = t.rfind('}')?;
    serde_json::from_str::<J>(&t[start..=end]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_read_out_of_a_fenced_reply() {
        let v = json_in("here it is\n```json\n{\"plan\": {\"tasks\": []}, \"verdict\": \"PLANNED nothing\"}\n```").unwrap();
        assert_eq!(v["verdict"], "PLANNED nothing");
    }

    #[test]
    fn plain_text_has_no_plan() {
        assert!(json_in("UNCHANGED nothing to do").is_none());
    }
}
