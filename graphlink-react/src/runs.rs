//! The model's own `<run>` clifflets (#1143). Each is a node of the seat (`membrane::Cliff:<ns>:<id>`) with several cells; a peer's table has a fixed number of slots and a node that is
//! never retired keeps them for ever. So every clifflet the mind wrote is retired as soon as the seat has answered it (`result`, or `error` when the block could not run): its cells become
//! `Gone` and, once acknowledged, their slots are reused (graphlink docs/shared-memory.md, 4b).
use graphlink_core::frame::Op;
use serde_json::{json, Value as J};

#[derive(Debug, Default)]
pub struct Runs { pending: Vec<String> }

impl Runs {
    pub fn new() -> Runs { Runs::default() }
    /// A clifflet was written: wait for its answer.
    pub fn add(&mut self, id: String) { self.pending.push(id); }
    /// How many clifflets have not answered yet.
    pub fn waiting(&self) -> usize { self.pending.len() }
    /// One turn: the retire of every clifflet that has answered. `read(eid, prop)` is the latest value of a cell of the seat.
    pub fn step(&mut self, read: &dyn Fn(&str, &str) -> Option<J>) -> Vec<Op> {
        let mut ops = Vec::new();
        self.pending.retain(|id| {
            let answered = read(id, "result").is_some() || read(id, "error").is_some();
            if answered { ops.push(Op::Wr { wid: format!("x-{}", id.rsplit(':').next().unwrap_or("")), id: id.clone(), prop: "retire".into(), value: json!(true) }); }
            !answered
        });
        ops
    }
}
