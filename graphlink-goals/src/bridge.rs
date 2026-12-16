//! One turn of the goals peer: take the writes the seat forwards to `<ns>::...`, apply them to the durable goal graph, answer
//! each with its verdict, and publish the whole map (only changed cells) so the seat's field holds the replicas the reactor,
//! the page and Memo read. An entity removed from the state is retired from the peer's table.
//!
//! The state is behind a mutex shared with the background turn threads: this tick holds it only for the short state
//! operations, never across a model or door call, so forwarded reads and writes are answered while a planner or worker runs.
use crate::model::ToolBroker;
use crate::peer::Peer;
use crate::state::{State, NS, DEFAULT_GOAL, DEFAULT_TEXT};
use graphlink_core::frame::{Op, Target, ValBody};
use graphlink_core::link::Event;
use serde_json::{Map, Value as J};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};

pub struct Bridge {
    peer: Peer,
    state: Arc<Mutex<State>>,
    broker: Arc<ToolBroker>,
    warned: HashSet<String>,
    state_sig: Option<(String, String)>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// The reports a goal hands to the reactor: a normal mailbox row, never a chat post.
fn report_values(notices: Vec<(String, String)>, now: f64) -> Vec<J> {
    notices.into_iter().map(|(goal, text)| serde_json::json!({
        "goal": format!("{NS}::Goal:{goal}"), "text": text, "at": now, "sig": format!("{goal}:{text}")
    })).collect()
}

fn report_op(now: f64, reports: Vec<J>) -> Op {
    Op::Wr { wid: format!("notice-{now}"), id: "membrane::GoalReports:main".into(), prop: "reports".into(), value: J::Array(reports) }
}

/// The two reserved ids the seat reads of a peer: `<ns>::#list:<Class>.ids` and `<ns>::#meta:<Class>:<key>.meta`.
/// The rows are the goal graph; a list is every row of that class, including keys with colons (`Task:<goal>:<key>`).
fn class_ids(rows: &std::collections::BTreeMap<String, Map<String, J>>, cls: &str) -> Vec<J> {
    let prefix = format!("{NS}::{cls}:");
    rows.keys().filter(|e| e.starts_with(&prefix))
        .filter_map(|e| e.strip_prefix(&format!("{NS}::")).map(|s| J::String(s.to_string()))).collect()
}
fn special_body(id: &str, rows: &std::collections::BTreeMap<String, Map<String, J>>) -> Option<ValBody> {
    let list = format!("{NS}::#list:");
    if let Some(cls) = id.strip_prefix(&list) {
        let ids = class_ids(rows, cls);
        return Some(ValBody::Props(J::Object([("ids".to_string(), J::Array(ids))].into_iter().collect())));
    }
    let meta = format!("{NS}::#meta:");
    if let Some(rest) = id.strip_prefix(&meta) {
        let (cls, _key) = rest.split_once(':')?;
        let eid = format!("{NS}::{rest}");
        let row = rows.get(&eid)?;
        let mut m = Map::new();
        m.insert("class".into(), J::String(cls.to_string()));
        m.insert("parents".into(), J::Array(vec![J::String(cls.to_string())]));
        m.insert("properties".into(), J::Array(row.keys().cloned().map(J::String).collect()));
        m.insert("getters".into(), J::Array(vec![]));
        m.insert("setters".into(), J::Array(vec![]));
        return Some(ValBody::Props(J::Object([("meta".to_string(), J::Object(m))].into_iter().collect())));
    }
    None
}

impl Bridge {
    pub fn new(peer: Peer, state: Arc<Mutex<State>>, broker: Arc<ToolBroker>) -> Bridge { Bridge { peer, state, broker, warned: HashSet::new(), state_sig: None } }
    pub fn peer(&self) -> &Peer { &self.peer }

    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        lock(&self.state).tick(now)?;
        let seen = self.peer.before();
        self.broker.service(&mut self.peer)?;
        let events = self.peer.poll()?;
        // A goal tells the reactor once when it is done or needs a decision, AFTER the peer has taken the seat's
        // hello: before that the link is not open and the notification would be dropped. The report mailbox is a
        // normal seat row; the reactor's `Vm.reports` path reads it and no chat message is posted.
        if self.peer.is_open() {
            let notices = lock(&self.state).notices(now)?;
            if !notices.is_empty() {
                let (defaults, reports): (Vec<_>, Vec<_>) = notices.into_iter().partition(|(g, _)| g == DEFAULT_GOAL);
                if !reports.is_empty() {
                    let op = report_op(now, report_values(reports, now));
                    if let Err(e) = self.peer.send_ops(vec![op]) { self.warn("notice", &format!("cannot hand goal reports to the seat: {e}")); }
                }
                for (_, text) in defaults {
                    // The chat only gets the ONE solicitation. A failed/stuck default task is machinery and stays in
                    // the graph/GoalState; it must never become a chat message.
                    if !text.starts_with(DEFAULT_TEXT) { continue; }
                    let op = Op::Wr { wid: format!("default-{}", now), id: "membrane::Chat:main".into(), prop: "post".into(), value: J::Object([
                        ("id".into(), J::String(format!("goal-default-{}", now))),
                        ("text".into(), J::String(text)),
                        ("by".into(), J::String("goal".into())),
                        ("queued".into(), J::Bool(true)),
                    ].into_iter().collect()) };
                    if let Err(e) = self.peer.send_ops(vec![op]) { self.warn("default", &format!("cannot solicit a goal in the chat: {e}")); }
                }
            }
            let asks = lock(&self.state).ask_notices(now)?;
            for (i, (goal, text)) in asks.into_iter().enumerate() {
                let op = Op::Wr { wid: format!("ask-{now}-{i}"), id: "membrane::Chat:main".into(), prop: "post".into(), value: J::Object([
                    ("id".into(), J::String(format!("goal-ask-{now}-{i}"))),
                    ("text".into(), J::String(text)),
                    ("by".into(), J::String("goal".into())),
                    ("queued".into(), J::Bool(true)),
                    ("goal".into(), J::String(goal)),
                ].into_iter().collect()) };
                if let Err(e) = self.peer.send_ops(vec![op]) { self.warn("ask", &format!("cannot ask the user in the chat: {e}")); }
            }
            // The seat's c1f cannot read a foreign `goals::` entity; publish the compact current state (with projects
            // and decisions) into the seat's root over this same link, so a run_cliff block can read it.
            let state = lock(&self.state).goal_state();
            let sig = (state["ids"].to_string(), state.to_string());
            if self.state_sig.as_ref() != Some(&sig) {
                let op = Op::Wr { wid: format!("state-{now}"), id: "membrane::GoalState:main".into(), prop: "state".into(), value: state };
                if let Err(e) = self.peer.send_ops(vec![op]) { self.warn("state", &format!("cannot publish the goal state to the seat: {e}")); }
                self.state_sig = Some(sig);
            }
        }
        for e in &events {
            match e {
                Event::Op(Op::Wr { wid, id, prop, value }) => {
                    let refused = lock(&self.state).apply(id, prop, value).err();
                    self.peer.reply(wid, refused)?;
                }
                Event::Op(Op::Read { id, props, rid }) => {
                    let rows = lock(&self.state).rows();
                    let body = special_body(id, &rows).unwrap_or_else(|| match rows.get(id) {
                        Some(row) => {
                            let mut out = Map::new();
                            if props.is_empty() {
                                for (k, v) in row { out.insert(k.clone(), v.clone()); }
                            } else {
                                for k in props { if let Some(v) = row.get(k) { out.insert(k.clone(), v.clone()); } }
                            }
                            ValBody::Props(J::Object(out))
                        }
                        None => ValBody::Gone,
                    });
                    if let Err(err) = self.peer.send_ops(vec![Op::Val { id: id.clone(), r: 1.0, rid: Some(rid.clone()), body }]) {
                        self.warn("read", &format!("cannot answer {id}.{props:?}: {err}"));
                    }
                }
                Event::Op(Op::Sub { target, props, .. }) => {
                    // Answer the subscription from the current rows. Do NOT publish the whole table here: a read
                    // that subscribes must get its answer before a large publish can fill the ring and stall it.
                    let rows = lock(&self.state).rows();
                    let mut ops = vec![];
                    if let Target::Id(id) = target {
                        if let Some(body) = special_body(id, &rows) {
                            if let Err(e) = self.peer.send_ops(vec![Op::Val { id: id.clone(), r: 1.0, rid: None, body }]) {
                                self.warn("sub", &format!("cannot answer {id}: {e}"));
                            }
                            continue;
                        }
                    }
                    for (eid, row) in rows.iter() {
                        let hit = match target { Target::Id(i) => eid == i, Target::Prefix(p) => eid.starts_with(p.as_str()) };
                        if !hit { continue; }
                        let mut out = Map::new();
                        match props {
                            None => for (k, v) in row { out.insert(k.clone(), v.clone()); },
                            Some(names) if names.is_empty() => for (k, v) in row { out.insert(k.clone(), v.clone()); },
                            Some(names) => for k in names { if let Some(v) = row.get(k) { out.insert(k.clone(), v.clone()); } },
                        }
                        ops.push(Op::Val { id: eid.clone(), r: 1.0, rid: None, body: ValBody::Props(J::Object(out)) });
                    }
                    if !ops.is_empty() { if let Err(e) = self.peer.send_ops(ops) { self.warn("sub", &format!("cannot answer sub: {e}")); } }
                },
                _ => {}
            }
        }
        if self.peer.is_open() { self.publish(); }
        self.peer.after(seen)
    }

    fn publish(&mut self) {
        let rows = lock(&self.state).rows();
        // The reserved peer reads are cells too: a v1 seat's `follow` reads what it asked for from this table, not
        // from a pushed link frame. Publish the class lists and the meta of every row so instances('<ns>::<Class>')
        // and entity_read's index are served.
        for cls in ["Goal", "Task", "Wait", "Decision", "Project", "Result", "Issue"] {
            let ids = class_ids(&rows, cls);
            if let Err(e) = self.peer.publish(&format!("{NS}::#list:{cls}"), "ids", &J::Array(ids)) { self.warn("list", &format!("cannot publish #list:{cls}: {e}")); }
        }
        for (eid, props) in &rows {
            if let Some(rest) = eid.strip_prefix(&format!("{NS}::")) {
                let meta_eid = format!("{NS}::#meta:{rest}");
                if let Some(ValBody::Props(payload)) = special_body(&meta_eid, &rows) {
                    if let Some(meta) = payload.get("meta") {
                        if let Err(e) = self.peer.publish(&meta_eid, "meta", meta) { self.warn("meta", &format!("cannot publish {meta_eid}: {e}")); }
                    }
                }
            }
            for (prop, value) in props {
                if let Err(e) = self.peer.publish(eid, prop, value) { self.warn("publish", &format!("cannot publish {eid}.{prop} yet: {e}")); }
            }
        }
        for eid in self.peer.nodes() {
            if !rows.contains_key(&eid) {
                if let Err(e) = self.peer.retire(&eid) { self.warn("retire", &format!("cannot retire {eid}: {e}")); }
            }
        }
    }

    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-goals: {what}"); } }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_lists_include_nested_keys_like_tasks_and_decisions() {
        let mut rows: std::collections::BTreeMap<String, Map<String, J>> = Default::default();
        rows.insert("goals::Goal:g".into(), Map::new());
        rows.insert("goals::Task:g:memory".into(), Map::new());
        rows.insert("goals::Decision:g:d1".into(), Map::new());
        rows.insert("goals::Project:main".into(), Map::new());
        rows.insert("goals::Result:g:memory:1".into(), Map::new());
        assert_eq!(class_ids(&rows, "Task"), vec![J::String("Task:g:memory".into())]);
        assert_eq!(class_ids(&rows, "Decision"), vec![J::String("Decision:g:d1".into())]);
        assert_eq!(class_ids(&rows, "Result"), vec![J::String("Result:g:memory:1".into())]);
        assert_eq!(class_ids(&rows, "Goal"), vec![J::String("Goal:g".into())]);
    }

    #[test]
    fn a_goal_notice_is_a_report_mailbox_write_not_a_chat_post() {
        let reports = report_values(vec![("g".into(), "needs you".into())], 7.0);
        assert_eq!(reports[0]["goal"], "goals::Goal:g");
        assert_eq!(reports[0]["text"], "needs you");
        match report_op(7.0, reports) {
            Op::Wr { id, prop, value, .. } => {
                assert_eq!(id, "membrane::GoalReports:main");
                assert_eq!(prop, "reports");
                assert!(value.as_array().map_or(false, |v| v.len() == 1));
            }
            other => panic!("expected a write, got {other:?}"),
        }
    }
}
