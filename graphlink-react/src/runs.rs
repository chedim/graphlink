//! The model's own clifflets (#1143). Each is a node of the seat (`membrane::Cliff:<ns>:<id>`) with several cells; a peer's table has a fixed number of slots and a node that is
//! never retired keeps them for ever. So every clifflet the mind wrote is retired as soon as the seat has answered it (`result`, or `error` when the block could not run): its cells become
//! `Gone` and, once acknowledged, their slots are reused (graphlink docs/shared-memory.md, 4b). Its answer is kept once and shown in the next window, so the model sees what its own block did.
//!
//! THE REPLY IS THE PROGRAM'S VALUE (docs/messenger.md): the mind's whole reply is ONE c1f program run by the seat's clifflet runner; the program's value (the runner's `result`) is the reply,
//! and the batch it answers (the messages that waited when it was written) is carried HERE so the mind can mark them out and build the message from the value. The `batch` is the snapshot the
//! mind took at `begin` (`self.answering`); an empty batch is an idle (unprompted) turn.
use graphlink_core::frame::Op;
use serde_json::{json, Value as J};

/// How much of a clifflet's answer the window shows.
const ANSWER_CAP: usize = 400;

#[derive(Debug, Default)]
pub struct Runs { pending: Vec<(String, Vec<(String, f64)>)>, answers: Vec<String>, results: Vec<(String, bool, String, Vec<(String, f64)>)> }

impl Runs {
    pub fn new() -> Runs { Runs::default() }
    /// A clifflet was written, answering `batch` (empty: idle). Wait for its answer.
    pub fn add(&mut self, id: String, batch: Vec<(String, f64)>) { self.pending.push((id, batch)); }
    /// How many clifflets have not answered yet.
    pub fn waiting(&self) -> usize { self.pending.len() }
    /// A clifflet's answer is waiting to be shown.
    pub fn has_answers(&self) -> bool { !self.answers.is_empty() }
    /// Take the answers, ONCE: they are gone from here when taken.
    pub fn take_answers(&mut self) -> Vec<String> { std::mem::take(&mut self.answers) }
    /// Take the raw results, ONCE: `(id, ok, value-text, the batch it answered)`. The mind builds the reply from an ok value and marks the batch; an error is fed back and the turn re-runs.
    pub fn take_results(&mut self) -> Vec<(String, bool, String, Vec<(String, f64)>)> { std::mem::take(&mut self.results) }
    /// One turn: the retire of every clifflet that has answered, and its answer kept for the window. `read(eid, prop)` is the latest value of a cell of the seat.
    pub fn step(&mut self, read: &dyn Fn(&str, &str) -> Option<J>) -> Vec<Op> {
        let mut ops = Vec::new();
        self.pending.retain(|(id, batch)| {
            let said = read(id, "result").filter(|v| !v.is_null()).map(|v| (true, v)).or_else(|| read(id, "error").filter(|v| !v.is_null()).map(|v| (false, v)));
            let Some((ok, v)) = said else { return true };
            let text = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
            let head: String = text.chars().take(ANSWER_CAP).collect();
            let cut = if text.chars().count() > ANSWER_CAP { " ..." } else { "" };
            self.answers.push(format!("-- your run [{id}] {}: {head}{cut}", if ok { "said" } else { "failed" }));
            self.results.push((id.clone(), ok, text.clone(), batch.clone()));
            ops.push(Op::Wr { wid: format!("x-{}", id.rsplit(':').next().unwrap_or("")), id: id.clone(), prop: "retire".into(), value: json!(true) });
            false
        });
        ops
    }
}
