//! The writable Process entities (src/proc.rs + src/bridge.rs): the seat describes a program by creating `os::Process:<key>` with its command (a list of words, no shell), runs it by making the key a
//! member of `os::Processes:running`, stops it by removing it, and the peer publishes its status/output; a write to anything else is refused.
mod common;
use common::*;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use graphlink_os::bridge::Bridge;
use graphlink_os::observe::{Node, Source};
use graphlink_os::proc::Jobs;
use std::sync::{Arc, Mutex};
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn rig(tag: &str) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, Vec::new(), Jobs::new().max_jobs(8).out_cap(1500).run_timeout_s(30.0));
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b)
}

fn wait(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str, want: J) -> J {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if let Some(v) = seat.cell(eid, prop) { if v == want { return v; } }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", seat.cell(eid, prop));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_process_created_with_its_props_runs_at_once_as_the_peers_child() {
    let (mut seat, mut b) = rig("pr1");
    seat.write("w1", "os::Process:e", "", json!({"props": json!({"command":["/bin/echo","hi"]})}));
    wait(&mut seat, &mut b, "os::Process:e", "output", json!("hi\n"));
    wait(&mut seat, &mut b, "os::Process:e", "status", json!("exited"));
    assert_eq!(seat.cell("os::Process:e", "rc"), Some(json!(0)));
    assert_eq!(seat.cell("os::Process:e", "running"), Some(json!(false)));
    assert_eq!(seat.cell("os::Process:e", "parent"), Some(json!(me())), "the peer's own process, read back: the spawn made it");

    // a signal stops it (it is the program's child: the signal entity is the way); it stays readable
    seat.write("w3", "os::Process:s", "", json!({"props": json!({"command":["/bin/sleep","30"]})}));
    wait(&mut seat, &mut b, "os::Process:s", "status", json!("running"));
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!(["s"]));   // derived from the children
    seat.write("w5", "os::Process:s:signal:1", "signo", json!(9));
    wait(&mut seat, &mut b, "os::Process:s", "running", json!(false));
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!([]));
}

/// The peer's own process entity, the parent of every program it starts (the rigs observe nothing, so it is its `pid` alone).
fn me() -> String { format!("os::Process:{}", std::process::id()) }

/// `parent` is a fact the spawn made, not a prop to write: any write of it is refused, creating or after.
#[test]
fn parent_is_read_only_the_spawn_made_it() {
    let (mut seat, mut b) = rig("par-ro");
    seat.write("w1", "os::Process:a", "", json!({"props": json!({"command":["/bin/sleep","30"]})}));
    wait(&mut seat, &mut b, "os::Process:a", "parent", json!(me()));
    seat.write("w2", "os::Process:a", "parent", json!(""));
    seat.write("w3", "os::Process:b", "", json!({"props": json!({"command":["/bin/echo","x"], "parent": me()})}));
    seat.write("w4", "os::Process:c", "parent", json!(me()));
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    for w in ["w2", "w3", "w4"] { assert!(matches!(refusal(&seat, w), Some(Some(why)) if why.contains("parent") && why.contains("read-only")), "{w}: {:?}", refusal(&seat, w)); }
    assert_eq!(seat.cell("os::Process:a", "status"), Some(json!("running")), "a refused write changes nothing");
    assert!(seat.cell("os::Process:b", "status").is_none() && seat.cell("os::Process:c", "status").is_none(), "and nothing was made");
}

/// Two Processes created at once both run (each is its own spawn: no shared list is written).
#[test]
fn two_processes_created_at_once_both_run() {
    let (mut seat, mut b) = rig("par-two");
    seat.write("w1", "os::Process:x", "", json!({"props": json!({"command":["/bin/sleep","30"]})}));
    seat.write("w2", "os::Process:y", "", json!({"props": json!({"command":["/bin/sleep","30"]})}));
    wait(&mut seat, &mut b, "os::Process:x", "status", json!("running"));
    wait(&mut seat, &mut b, "os::Process:y", "status", json!("running"));
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!(["x", "y"]));
    seat.write("w3", "os::Processes:running", "members", json!([]));   // cleanup, the compatibility route
    wait(&mut seat, &mut b, "os::Process:x", "status", json!("stopped"));
}

/// A refused spawn makes nothing, and a Process whose props arrive one at a time starts when its `command` does: what is written after it is refused (one-shot).
#[test]
fn a_failed_spawn_makes_nothing_and_command_is_the_spawn_when_props_come_one_at_a_time() {
    let (mut seat, mut b) = rig("par-slot");
    seat.write("w1", "os::Process:d", "", json!({"props": json!({"command":["/nonexistent/prog"]})}));
    seat.write("w2", "os::Process:s", "cwd", json!("/"));
    seat.write("w3", "os::Process:s", "command", json!(["/bin/sh", "-c", "pwd"]));
    seat.write("w4", "os::Process:s", "timeout_s", json!(5));
    wait(&mut seat, &mut b, "os::Process:s", "output", json!("/\n"));
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(matches!(refusal(&seat, "w1"), Some(Some(_))));
    assert!(seat.cell("os::Process:d", "status").is_none(), "nothing was made");
    assert!(matches!(refusal(&seat, "w4"), Some(Some(why)) if why.contains("one-shot")), "{:?}", refusal(&seat, "w4"));
}

/// `argv` is no field of a Process: a Process described by it is refused and nothing is made, whether the props come at once or one at a time.
#[test]
fn argv_is_no_field_of_a_process() {
    let (mut seat, mut b) = rig("par-argv");
    seat.write("w1", "os::Process:a", "", json!({"props": json!({"argv":["/bin/echo","hi"]})}));
    seat.write("w2", "os::Process:b", "argv", json!(["/bin/echo", "hi"]));
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(matches!(refusal(&seat, "w1"), Some(Some(why)) if why.contains("command")), "{:?}", refusal(&seat, "w1"));
    assert!(matches!(refusal(&seat, "w2"), Some(Some(_))), "{:?}", refusal(&seat, "w2"));
    assert!(seat.cell("os::Process:a", "status").is_none() && seat.cell("os::Process:b", "status").is_none(), "nothing was made");
}

/// The compatibility route (#1143): writing the whole `members` list still stops what leaves it; it is a read-modify-write of one shared list, so a list written from a snapshot that lacks a process stops that process.
#[test]
fn the_members_write_still_stops_what_leaves_the_list() {
    let (mut seat, mut b) = rig("par-members");
    seat.write("w1", "os::Process:p", "", json!({"props": json!({"command":["/bin/sleep","30"]})}));
    seat.write("w2", "os::Process:q", "", json!({"props": json!({"command":["/bin/sleep","30"]})}));
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!(["p", "q"]));
    seat.write("w3", "os::Processes:running", "members", json!(["q"]));
    wait(&mut seat, &mut b, "os::Process:p", "status", json!("stopped"));
    seat.write("w4", "os::Processes:running", "members", json!([]));
    wait(&mut seat, &mut b, "os::Process:q", "status", json!("stopped"));
}

#[test]
fn a_signal_and_an_input_are_entities_attached_to_the_process() {
    let (mut seat, mut b) = rig("pr3");
    seat.write("w1", "os::Process:c", "", json!({"props": json!({"command":["/bin/cat"]})}));
    wait(&mut seat, &mut b, "os::Process:c", "status", json!("running"));
    seat.write("w3", "os::Process:c:stdin:1", "", json!({"props": json!({"text":"fed"})}));
    wait(&mut seat, &mut b, "os::Process:c:stdin:1", "delivered", json!(true));
    std::thread::sleep(Duration::from_millis(300));   // cat has echoed the line before it is signalled
    seat.write("w4", "os::Process:c:signal:1", "", json!({"props": json!({"signo": 15})}));
    wait(&mut seat, &mut b, "os::Process:c:signal:1", "delivered", json!(true));
    wait(&mut seat, &mut b, "os::Process:c:signal:1", "result", json!("delivered"));
    wait(&mut seat, &mut b, "os::Process:c", "output", json!("fed\n"));
    // the verbs are gone
    seat.write("w5", "os::Process:c", "stop", json!({"id":"x"}));
    seat.write("w6", "os::Process:c", "signal", json!({"id":"x"}));
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(seat.cell("os::Process:c", "stop_result").is_none() && seat.cell("os::Process:c", "signal_result").is_none());
}

#[test]
fn a_string_shell_line_is_refused() {
    let (mut seat, mut b) = rig("pr2");
    seat.write("w1", "os::Process:x", "", json!({"props": json!({"id":"1","cmd":"echo hi"})}));
    // the refusal goes back as a Res; the seat's pump records it, and no Process node is born
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(seat.cell("os::Process:x", "status").is_none(), "a shell string spawns nothing");
}

/// The peer says what it is (#1143): `<ns>::About:main` has a one-line `doc` and a help `text`; the text names how a program is run (creating `<ns>::Process:<key>` with a `command` list and attaching its key to `<ns>::Processes:running`; there is no shell)
/// and where its answer lands (`output`, `rc`, `status`), so a mind that reads it knows it can run commands.
#[test]
fn the_peer_writes_its_own_doc_and_help_on_its_about_entity() {
    let (mut seat, mut b) = rig("about");
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let doc = seat.cell("os::About:main", "doc").expect("the peer publishes its doc");
    let text = seat.cell("os::About:main", "text").expect("and its help text");
    assert!(doc.as_str().map_or(false, |d| !d.is_empty() && d.len() < 200), "one short line: {doc}");
    let t = text.as_str().unwrap_or("");
    for want in ["os::Process:", "os::Processes:running", "members", "STARTS", "command", "output", "rc", "status", "no shell"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
}

#[test]
fn a_process_and_its_acts_are_made_by_writing_their_props_one_at_a_time() {
    let (mut seat, mut b) = rig("pr-props");
    // the props come one write each: the ones before `command` are its spec, and `command` is the spawn
    seat.write("w1", "os::Process:p", "cwd", json!("/tmp"));
    seat.write("w3", "os::Process:p", "id", json!("k1"));
    seat.write("w2", "os::Process:p", "command", json!(["/bin/sh", "-c", "read l; echo got $l"]));
    wait(&mut seat, &mut b, "os::Process:p", "status", json!("running"));
    // an act is made by its first prop: the line it feeds ends the program, whose output is there once it has ended
    seat.write("w5", "os::Process:p:stdin:1", "text", json!("hello"));
    wait(&mut seat, &mut b, "os::Process:p:stdin:1", "delivered", json!(true));
    wait(&mut seat, &mut b, "os::Process:p", "output", json!("got hello\n"));
    // a signal is an act too
    seat.write("w6", "os::Process:q", "command", json!(["/bin/sleep", "30"]));
    wait(&mut seat, &mut b, "os::Process:q", "status", json!("running"));
    seat.write("w8", "os::Process:q:signal:1", "signo", json!(15));
    wait(&mut seat, &mut b, "os::Process:q:signal:1", "delivered", json!(true));
}

#[test]
fn a_channel_through_the_link_is_input_reads_and_a_close_each_saying_what_the_program_said() {
    let (mut seat, mut b) = rig("pr-chan");
    seat.write("w1", "os::Process:sh", "", json!({"props": json!({"command":["/bin/sh"]})}));
    wait(&mut seat, &mut b, "os::Process:sh", "status", json!("running"));
    // the shell keeps its state between the acts: a variable set by one is read by the next
    seat.write("w3", "os::Process:sh:stdin:1", "", json!({"props": json!({"text":"X=42; echo ready","until":"ready"})}));
    wait(&mut seat, &mut b, "os::Process:sh:stdin:1", "stdout", json!("ready\n"));
    seat.write("w4", "os::Process:sh:stdin:2", "", json!({"props": json!({"text":"echo x$X","until":"x42"})}));
    wait(&mut seat, &mut b, "os::Process:sh:stdin:2", "stdout", json!("x42\n"));
    seat.write("w5", "os::Process:sh:read:1", "", json!({"props": json!({"quiet_ms": 50})}));
    wait(&mut seat, &mut b, "os::Process:sh:read:1", "stdout", json!(""));
    seat.write("w6", "os::Process:sh:close:1", "", json!({"props": json!({})}));
    wait(&mut seat, &mut b, "os::Process:sh:close:1", "killed", json!(false));
    wait(&mut seat, &mut b, "os::Process:sh", "status", json!("exited"));
}

/// The seat's door writes the props of an entity one by one (`entity_create`): an act with more than one prop (an input with `until`, a read with `quiet_ms`) is made once, after the last write.
#[test]
fn an_act_made_by_writing_its_props_one_by_one_is_made_once_after_the_last_write() {
    let (mut seat, mut b) = rig("pr-act-props");
    seat.write("w1", "os::Process:sh", "", json!({"props": json!({"command":["/bin/sh"]})}));
    wait(&mut seat, &mut b, "os::Process:sh", "status", json!("running"));
    seat.write("w3", "os::Process:sh:stdin:1", "text", json!("X=42; echo ready"));
    seat.write("w4", "os::Process:sh:stdin:1", "until", json!("ready"));
    wait(&mut seat, &mut b, "os::Process:sh:stdin:1", "stdout", json!("ready\n"));
    seat.write("w5", "os::Process:sh:read:1", "quiet_ms", json!(50));
    wait(&mut seat, &mut b, "os::Process:sh:read:1", "stdout", json!(""));
    for w in ["w3", "w4", "w5"] { assert_eq!(refusal(&seat, w), Some(None), "{w} was accepted"); }
    seat.write("w6", "os::Process:sh:stdin:1", "text", json!("again"));
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(matches!(refusal(&seat, "w6"), Some(Some(_))), "a made act is not edited");
    seat.write("w7", "os::Process:sh:signal:1", "signo", json!(9));
    wait(&mut seat, &mut b, "os::Process:sh:signal:1", "delivered", json!(true));
}

/// An observer whose processes the test sets: `pid@start` keys, as the host backends publish them.
struct Fake(Arc<Mutex<Vec<String>>>);
impl Source for Fake {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        for k in self.0.lock().unwrap().iter() { out.push(Node::new(format!("{ns}::Process:{k}")).set("pid", k.split('@').next().unwrap().parse::<u32>().unwrap()).meta("os:fake", now)); }
    }
}
fn rig_observed(tag: &str, keys: &[&str]) -> (FakeSeat, Bridge, Arc<Mutex<Vec<String>>>) {
    let host = Arc::new(Mutex::new(keys.iter().map(|k| k.to_string()).collect::<Vec<_>>()));
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, vec![Box::new(Fake(host.clone()))], Jobs::new().max_jobs(8).out_cap(1500).run_timeout_s(30.0));
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b, host)
}
fn refusal(seat: &FakeSeat, wid: &str) -> Option<Option<String>> { seat.events.iter().find_map(|e| if let Event::Op(Op::Res { wid: w, refused }) = e { (w == wid).then(|| refused.clone()) } else { None }) }

/// The list is the map of the machine (#1143): the processes the host runs are in `Processes:running.members`, a managed one once (not again as its observed self), and one that ends leaves.
#[test]
fn the_running_list_is_what_the_machine_runs_managed_and_observed() {
    let (mut seat, mut b, host) = rig_observed("pr_map", &["100@5", "200@6"]);
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!(["100@5", "200@6"]));
    seat.write("w1", "os::Process:m", "", json!({"props": json!({"command":["/bin/sleep","30"]})}));
    seat.write("w2", "os::Processes:running", "members", json!(["m", "100@5", "200@6"]));
    wait(&mut seat, &mut b, "os::Process:m", "status", json!("running"));
    let pid = seat.cell("os::Process:m", "pid").and_then(|p| p.as_u64()).unwrap();
    host.lock().unwrap().push(format!("{pid}@7"));   // the host sees the managed program too
    host.lock().unwrap().retain(|k| k != "200@6");   // and 200 ended
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!(["m", "100@5"]));
    seat.write("w3", "os::Processes:running", "members", json!(["100@5"]));   // leaving: the managed one is stopped
    wait(&mut seat, &mut b, "os::Process:m", "status", json!("stopped"));
}

/// A write of the whole list made from an old snapshot (#1143): what appeared meanwhile is not stopped (an observed process leaves the list only by ending), and an observed key that ended since is no refusal.
#[test]
fn a_stale_list_does_not_touch_what_the_host_runs_and_is_not_refused_for_what_ended() {
    let (mut seat, mut b, _host) = rig_observed("pr_stale", &["100@5", "300@9"]);
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!(["100@5", "300@9"]));
    seat.write("w1", "os::Process:n", "", json!({"props": json!({"command":["/bin/sleep","30"]})}));
    // the snapshot has 100@5 (still there), 200@6 (ended since) and misses 300@9 (appeared since)
    seat.write("w2", "os::Processes:running", "members", json!(["n", "100@5", "200@6"]));
    wait(&mut seat, &mut b, "os::Process:n", "status", json!("running"));
    assert_eq!(refusal(&seat, "w2"), Some(None), "the whole write is accepted");
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!(["n", "100@5", "300@9"]));
    // a key that was never a process is still refused
    seat.write("w3", "os::Processes:running", "members", json!(["n", "nope"]));
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(matches!(refusal(&seat, "w3"), Some(Some(why)) if why.contains("no Process nope")));
    seat.write("w4", "os::Processes:running", "members", json!([]));
    for _ in 0..5 { b.tick(1_000.0).unwrap(); seat.pump(); }
}

/// The relation is an entity reference too (#1143): an observed process whose parent is in the observed set says `parent` (the id of that Process entity) beside the numeric `ppid`; one whose parent is not observed has none.
struct Tree;
impl Source for Tree {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        out.push(Node::new(format!("{ns}::Process:1@5")).set("pid", 1u32).set("ppid", 0u32).meta("os:fake", now));
        out.push(Node::new(format!("{ns}::Process:50@6")).set("pid", 50u32).set("ppid", 1u32).meta("os:fake", now));
        out.push(Node::new(format!("{ns}::Process:60@7")).set("pid", 60u32).set("ppid", 999u32).meta("os:fake", now));
    }
}
#[test]
fn an_observed_process_names_its_parent_as_an_entity() {
    let mut seat = FakeSeat::start("par-obs");
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, vec![Box::new(Tree)], Jobs::new());
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert_eq!(seat.cell("os::Process:50@6", "parent"), Some(json!("os::Process:1@5")));
    assert_eq!(seat.cell("os::Process:50@6", "ppid"), Some(json!(1)), "the number stays");
    assert!(seat.cell("os::Process:60@7", "parent").is_none(), "its parent is not observed: no reference");
    assert!(seat.cell("os::Process:1@5", "parent").is_none());
}

/// The seat sends the writes of one setter run as ONE batch: a Process made by `command`, `cwd` and `timeout_s` in one batch starts WITH its cwd and its timeout (written one by one, a prop after `command` is refused: the program has started).
#[test]
fn a_process_sent_as_one_batch_starts_with_its_cwd_and_timeout_whatever_the_order() {
    let (mut seat, mut b) = rig("pr-batch");
    seat.write_batch("b1", &[("os::Process:bp", "command", json!(["/bin/sh", "-c", "pwd"])), ("os::Process:bp", "cwd", json!("/tmp")), ("os::Process:bp", "timeout_s", json!(5))]);
    wait(&mut seat, &mut b, "os::Process:bp", "status", json!("exited"));
    assert_eq!(seat.receipts("b1"), vec![None], "one receipt, accepted");
    let out = seat.cell("os::Process:bp", "output").and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    assert!(out.contains("tmp"), "it ran in /tmp: {out:?}");
    seat.write_batch("b2", &[("os::Process:bt", "timeout_s", json!(1)), ("os::Process:bt", "command", json!(["/bin/sh", "-c", "sleep 30"]))]);
    let end = Instant::now() + Duration::from_secs(12);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if matches!(seat.cell("os::Process:bt", "status"), Some(s) if s != json!("running") && s != json!("created")) { break; }
        assert!(Instant::now() < end, "the timeout stops it: {:?}", seat.cell("os::Process:bt", "status"));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(seat.receipts("b2"), vec![None]);
}

#[test]
fn the_acts_of_a_process_sent_as_one_batch_are_made_once() {
    let (mut seat, mut b) = rig("pr-batch-act");
    seat.write("w1", "os::Process:sh", "", json!({"props": {"command": ["/bin/sh"]}}));
    wait(&mut seat, &mut b, "os::Process:sh", "status", json!("running"));
    seat.write_batch("b1", &[("os::Process:sh:stdin:1", "text", json!("echo ready")), ("os::Process:sh:stdin:1", "until", json!("ready"))]);
    wait(&mut seat, &mut b, "os::Process:sh:stdin:1", "stdout", json!("ready\n"));
    assert_eq!(seat.receipts("b1"), vec![None]);
}

#[test]
fn a_refused_batch_starts_no_process() {
    let (mut seat, mut b) = rig("pr-batch-refused");
    seat.write_batch("b1", &[("os::Process:rb", "cwd", json!("/tmp")), ("os::Process:rb", "parent", json!("x"))]);
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let r = seat.receipts("b1");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    seat.write("w2", "os::Process:rb", "command", json!(["/bin/sh", "-c", "pwd"]));
    wait(&mut seat, &mut b, "os::Process:rb", "status", json!("exited"));
    assert_ne!(seat.cell("os::Process:rb", "cwd"), Some(json!("/tmp")), "the cwd of the refused batch was forgotten");
}
