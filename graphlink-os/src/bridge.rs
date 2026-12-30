//! The turn of the bridge: the observer's nodes into the peer's cells (only what changed is written; a node that is gone is retired), AND the host's
//! `Process` entities made writable (docs/entity-api.md): the seat edits the graph and the peer makes the host match. `<ns>::Process:<key>` describes a program (a command: a list of words, no shell);
//! a Process created with its props starts at once as a child of this peer (`parent` reads back this peer's own process entity, read-only); `<ns>::Processes:running.members` is derived and a write of it still attaches and detaches (compatibility); `<ns>::Process:<key>:signal:<n>`, `:stdin:<n>`, `:read:<n>` and `:close:<n>` are acts.
use crate::observe::{Node, Source};
use crate::peer::Peer;
use crate::proc::Jobs;
use graphlink_core::batch;
use graphlink_core::draft::Drafts;
use serde_json::Value as J;
use std::collections::{HashMap, HashSet};

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    sources: Vec<Box<dyn Source>>,
    warned: HashSet<String>,
    jobs: Jobs,
    /// The props last published per eid: a node whose settled props did not move keeps its cells.
    seen: HashMap<String, Vec<(String, J)>>,
    /// the props of a Process written one at a time, kept until its `command` comes
    drafts: HashMap<String, serde_json::Map<String, J>>,
    /// the acts the seat is making prop by prop (its door writes `text`, then `until`, ...): made when a turn passes with no write to them
    act_drafts: Drafts,
    now: f64,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, sources: Vec<Box<dyn Source>>, jobs: Jobs) -> Bridge {
        Bridge { peer, ns: ns.to_string(), sources, warned: HashSet::new(), jobs, seen: HashMap::new(), drafts: HashMap::new(), act_drafts: Drafts::new(), now: 0.0 }
    }

    /// One turn: take what the seat sent (an edit of the process graph; anything else is refused), reap/check the processes, and once the link is open make the cells
    /// say what the host says now.
    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(mut w) = batch::writes(e) {
                // a Process starts at its `command`: the props that go with it (cwd, timeout_s, ...) of the same batch come first
                w.last(|id, prop| prop == "command" && self.act_of(id).is_none());
                self.now = now;
                let refused = w.run(self, Bridge::made, Bridge::write, Bridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        self.make_acts(now);
        if self.peer.is_open() {
            self.jobs.reap(now);
            self.sync(now);
        }
        self.peer.drive()?;
        Ok(())
    }

    /// The turn's clock, for the writes of a batch.
    fn write(&mut self, id: &str, prop: &str, value: &J) -> Option<String> { let now = self.now; self.exec(id, prop, value, now) }

    /// A Process or an act of this id is there (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool {
        if let Some((key, kind, n)) = self.act_of(id) { return self.jobs.has_act(key, kind, n); }
        id.strip_prefix(&format!("{}::Process:", self.ns)).is_none_or(|k| self.jobs.exists(k))
    }

    /// A refused batch takes back what it began: an act's draft, a Process's draft, and a Process it started (stopped and forgotten).
    fn discard(&mut self, id: &str) {
        if self.act_of(id).is_some() { self.act_drafts.forget(id); return; }
        if let Some(k) = id.strip_prefix(&format!("{}::Process:", self.ns)) { self.drafts.remove(k); self.jobs.discard(k); }
    }

    /// The acts written prop by prop in an earlier turn and not since are made now, once, with what was written; one that cannot be made exists, not delivered, with the reason.
    fn make_acts(&mut self, now: f64) {
        for (id, props) in self.act_drafts.ready() {
            let Some((key, kind, n)) = self.act_of(&id).map(|(k, kind, n)| (k.to_string(), kind, n.to_string())) else { continue };
            if let Some(why) = self.jobs.act(&key, kind, &n, &J::Object(props), now) {
                if !self.jobs.fail_act(&key, kind, &n, &why) { self.warn("act", &format!("{id}: {why}")); }
            }
        }
    }

    /// `(key, kind, n)` when `id` is an act of a Process of this peer.
    fn act_of<'a>(&self, id: &'a str) -> Option<(&'a str, &'static str, &'a str)> {
        let tail = id.strip_prefix(&format!("{}::Process:", self.ns))?;
        [(":signal:", "signal"), (":stdin:", "stdin"), (":read:", "read"), (":close:", "close")].into_iter().find_map(|(sep, kind)| tail.split_once(sep).map(|(k, n)| (k, kind, n)))
    }

    /// A forwarded write (an edit of the graph): a Process is created or removed, `Processes:running.members` is set (what enters runs, what leaves stops), a signal or an input
    /// entity is created on a Process; everything else is a live reading.
    fn exec(&mut self, id: &str, prop: &str, value: &J, now: f64) -> Option<String> {
        if id == format!("{}::Processes:running", self.ns) {
            return if prop == "members" { self.jobs.set_members(value, now) } else { Some(format!("{id}.{prop} is not writable: only `members` is (the compatibility route; a Process starts when it is created)")) };
        }
        let prefix = format!("{}::Process:", self.ns);
        let Some(tail) = id.strip_prefix(&prefix).filter(|k| !k.is_empty()) else {
            return Some(format!("{id} is read-only: only {prefix}<key> (and its :signal:<n>, :stdin:<n>, :read:<n> and :close:<n>) and {}::Processes:running.members can be written", self.ns));
        };
        let act = self.act_of(id);
        match (act, prop) {
            (Some((key, kind, n)), "") if !value.is_null() => self.jobs.act(key, kind, n, value, now),
            (Some(_), "") if self.act_drafts.has(id) => { self.act_drafts.forget(id); None }
            // written prop by prop (the seat's door makes an entity so): kept, the act is made when the writes are over
            (Some((key, kind, n)), p) if !self.jobs.has_act(key, kind, n) => { self.act_drafts.write(id, p, value); None }
            (Some(_), _) => Some(format!("{id}: an act is made by creating it; it is not edited")),
            (None, "") if value.is_null() => self.jobs.delete(tail),
            (None, "") => match value.get("props") { Some(p) => self.make(tail, p, now), None => Some(format!("{id}: give the Process its props {{command, ...}}")) },
            (None, "parent") => Some(format!("{id}.parent is read-only: a program's parent is the peer that started it (create the Process to start it; signal or close it to stop it)")),
            (None, p) if ["id", "command", "cwd", "env_from", "stdin", "stdin_from", "stdout_to", "timeout_s"].contains(&p) => {
                // a Process made by separate writes: the props wait until `command` is there, and the ones after it join the spec
                let key = tail.to_string();
                if self.jobs.exists(&key) { return self.jobs.set_prop(&key, p, value); }
                let draft = self.drafts.entry(key.clone()).or_default();
                draft.insert(p.to_string(), value.clone());
                if p == "command" { let d = serde_json::Value::Object(self.drafts.remove(&key).unwrap_or_default()); return self.make(&key, &d, now); }
                None
            }
            (None, _) => Some(format!("{id}.{prop} is not writable: change the graph (create it to run it, signal or close it to stop it)")),
        }
    }

    /// A Process is made with its props and STARTED in the same step, as a child of this peer (`parent` is the spawn's fact, never a prop to write); a refused start leaves nothing made.
    fn make(&mut self, key: &str, props: &J, now: f64) -> Option<String> {
        if props.get("parent").is_some() { return Some(format!("{}::Process:{key}.parent is read-only: a program's parent is the peer that started it", self.ns)); }
        if let Some(why) = self.jobs.create(key, props) { return Some(why); }
        if let Some(why) = self.jobs.attach(key, now) { let _ = self.jobs.delete(key); return Some(why); }
        None
    }

    fn warn(&mut self, kind: &str, what: &str) { if self.warned.insert(format!("{kind}:{what}")) { eprintln!("graphlink-os: {what}"); } }

    /// Observe, then write the changes and retire the gone. The managed Processes are part of the live set, so the observer never retires them.
    fn sync(&mut self, now: f64) {
        let mut nodes: Vec<Node> = Vec::new();
        for s in self.sources.iter_mut() { s.observe(&self.ns, now, &mut nodes); }
        // the host's processes are members of the running list beside the managed ones (a managed program once, by its own key)
        let prefix = format!("{}::Process:", self.ns);
        let managed = self.jobs.managed_pids();
        let observed: Vec<(String, i64)> = nodes.iter().filter_map(|n| {
            let key = n.eid.strip_prefix(&prefix)?;
            let pid = n.props.iter().find(|(k, _)| k == "pid")?.1.as_i64()?;
            key.contains('@').then(|| (key.to_string(), pid))
        }).collect();
        // the relation as an entity reference, beside the numeric `ppid`: the parent's Process entity when it is observed too
        let is_obs = |n: &Node| n.eid.strip_prefix(&prefix).is_some_and(|k| k.contains('@'));
        let by_pid: HashMap<i64, String> = nodes.iter().filter(|n| is_obs(n)).filter_map(|n| Some((n.props.iter().find(|(k, _)| k == "pid")?.1.as_i64()?, n.eid.clone()))).collect();
        for n in nodes.iter_mut().filter(|n| is_obs(n)) {
            let parent = n.props.iter().find(|(k, _)| k == "ppid").and_then(|(_, v)| v.as_i64()).and_then(|pp| by_pid.get(&pp)).cloned();
            if let Some(p) = parent { n.props.push(("parent".into(), J::String(p))); }
        }
        self.jobs.set_observed(observed.iter().map(|(k, _)| k.clone()));
        nodes.extend(self.jobs.nodes(&self.ns, now));
        let running = format!("{}::Processes:running", self.ns);
        if let Some(list) = nodes.iter_mut().find(|n| n.eid == running).and_then(|n| n.props.iter_mut().find(|(k, _)| k == "members")).and_then(|(_, v)| v.as_array_mut()) {
            list.extend(observed.into_iter().filter(|(_, pid)| !managed.contains(&(*pid as i32))).map(|(k, _)| J::String(k)));
        }
        nodes.push(Node::new(format!("{}::About:main", self.ns)).set("doc", ABOUT_DOC).set("text", about_text(&self.ns, &self.jobs.parent_id(&self.ns))));
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        for n in &nodes {
            live.insert(n.eid.clone());
            if let Some((meta_id, _)) = meta_node(&self.ns, n) { live.insert(meta_id); }
            if !changed(self.seen.get(&n.eid), &n.props) { seen.insert(n.eid.clone(), n.props.clone()); continue; }
            for (name, v) in &n.props {
                if let Err(e) = self.peer.publish(&n.eid, name, v) { self.warn("publish", &format!("cannot publish {}.{name} yet: {e}", n.eid)); }
            }
            if let Some((meta_id, m)) = meta_node(&self.ns, n) {
                if let Err(e) = self.peer.publish(&meta_id, "meta", &m) { self.warn("meta", &format!("cannot publish {meta_id} yet: {e}")); }
            }
            seen.insert(n.eid.clone(), n.props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) {
            if let Err(e) = self.peer.retire(&gone) { self.warn("retire", &format!("cannot retire {gone}: {e}")); }
        }
    }
}

/// What this peer says about itself, on `<ns>::About:main` (the doc is one line; the text is what a mind reads to use the peer).
const ABOUT_DOC: &str = "the computer Memo runs on: live readings of its processes, memory, disks and network, and a way to run programs";
fn about_text(ns: &str, me: &str) -> String {
    format!("This peer is the computer. Its entities under {ns}:: are live readings of the host (Host, Cpu, Memory, Mount, Net, Process): read-only, except the processes it runs for you. \
To run a program: create {ns}::Process:<key> with {{\"command\": [\"/bin/echo\", \"hi\"]}}, where <key> is a new name of yours. Creating it with its props at once STARTS it, as a child of this peer's own process ({me}, which its read-only `parent` names); a program that does not start is refused and nothing is made, and a prop written after `command` is refused (a Process is one-shot). To stop it, create a signal on it (below) or a close; {ns}::Processes:running.members lists what runs (derived; writing it still works as the compatibility route, and a key that leaves the list is SIGKILLed). command is a list of words: there is no shell, \
so to use shell features run [\"/bin/sh\", \"-c\", \"<line>\"]. Optional: cwd, timeout_s, stdin. Read the answer on the Process entity: status (created, running, exited, stopped, timeout), rc (the exit code), \
output and errors (what it printed). To signal a running program create {ns}::Process:<key>:signal:<n> with {{\"signo\": 15}}; to feed it input create {ns}::Process:<key>:stdin:<n> with {{\"text\": \"...\"}} (the program must be started without `stdin`, to keep its input open); \
each says `delivered` and `result` on itself, and an input, a {ns}::Process:<key>:read:<n> (optional: until, quiet_ms, timeout_s) and a {ns}::Process:<key>:close:<n> (ends the input, then SIGTERM, then SIGKILL) also say what the program printed since the last of them: stdout, stderr, matched, status. A Process is one-shot: after it exits it cannot run again, so create a new key for the next program.")
}

/// The names of a node as the seat reads them (`meta('<ns>::<Class>:<key>')` there reads `<ns>::#meta:<Class>:<key>.meta`, pending until this is published): the class, its parents, the properties the node holds,
/// and, for `Processes:running`, its one setter `members`. None for an id that is not `<ns>::<Class>:<key>`.
pub fn meta_node(ns: &str, node: &Node) -> Option<(String, J)> {
    let rest = node.eid.strip_prefix(&format!("{ns}::"))?;
    let (class, _key) = rest.split_once(':')?;
    let mut properties: Vec<&str> = node.props.iter().map(|(k, _)| k.as_str()).collect();
    let act_of = |k: &str| rest.contains(&format!(":{k}:"));
    if class == "Process" && !["signal", "stdin", "read", "close"].iter().any(|k| act_of(k)) { for n in ["output", "errors", "finished"] { if !properties.contains(&n) { properties.push(n); } } }   // a running program has not produced them: the seat reads them as pending
    let setters: Vec<J> = if rest == "Processes:running" { vec![serde_json::json!({"name": "members", "prop": "members"})] } else { vec![] };
    let class = if act_of("signal") { "Signal" } else if act_of("stdin") { "Stdin" } else if act_of("read") { "Read" } else if act_of("close") { "Close" } else { class };
    Some((format!("{ns}::#meta:{rest}"), serde_json::json!({
        "class": class, "parents": [class], "properties": properties, "getters": [], "setters": setters,
    })))
}

/// Whether a node's SETTLED props (all but `observed_at`) differ from what was last published: only then is it republished.
fn changed(prev: Option<&Vec<(String, J)>>, props: &[(String, J)]) -> bool {
    let settled = |ps: &[(String, J)]| -> Vec<(String, J)> { ps.iter().filter(|(k, _)| k != "observed_at").cloned().collect() };
    prev.map_or(true, |p| settled(p) != settled(props))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn props(a: i64, t: f64) -> Vec<(String, J)> {
        vec![("a".into(), json!(a)), ("source".into(), json!("os:fs")), ("observed_at".into(), json!(t))]
    }

    #[test]
    fn every_node_has_a_meta_the_seat_can_read_so_its_names_are_not_pending_for_ever() {
        // the seat's `meta('os::Class:key')` reads `os::#meta:Class:key`.meta, pending until the owner publishes it (docs/graph-link.md, "First read")
        let n = Node::new("os::Process:k").set("status", "exited").set("rc", 0).set("observed_at", 1.0);
        let (id, m) = meta_node("os", &n).expect("a Class:key node has a meta");
        assert_eq!(id, "os::#meta:Process:k");
        assert_eq!(m["class"], "Process");
        assert_eq!(m["parents"], json!(["Process"]));
        assert_eq!(m["properties"], json!(["status", "rc", "observed_at", "output", "errors", "finished"]), "the names of what a running program has not produced are listed too: the seat reads them as pending");
        assert_eq!(m["getters"], json!([]));
        // no verbs: a Process has no setters; the collection of the running ones has `members` (the compatibility route)
        assert_eq!(m["setters"], json!([]));
        let (_, coll) = meta_node("os", &Node::new("os::Processes:running").set("members", json!([]))).unwrap();
        assert_eq!(coll["setters"], json!([{"name": "members", "prop": "members"}]));
        let (_, sig) = meta_node("os", &Node::new("os::Process:k:signal:1").set("signo", 15)).unwrap();
        assert_eq!(sig["class"], "Signal");
        let host = Node::new("os::Host:main").set("hostname", "h");
        assert_eq!(meta_node("os", &host).unwrap().1["setters"], json!([]));
        assert!(meta_node("os", &Node::new("os::nonsense")).is_none(), "an id with no class and key has no meta");
        assert!(meta_node("os", &Node::new("other::Host:main")).is_none(), "another namespace's node is not this peer's");
    }

    #[test]
    fn only_a_moved_read_time_is_not_a_change() {
        let prev = props(1, 1.0);
        assert!(!changed(Some(&prev), &props(1, 2.0)), "only observed_at moved: keep the cells");
        assert!(changed(Some(&prev), &props(2, 2.0)), "a settled value moved: republish");
        assert!(changed(None, &props(1, 2.0)), "a new node is a change");
    }
}
