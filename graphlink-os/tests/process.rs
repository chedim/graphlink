//! The writable Process entities (src/proc.rs + src/bridge.rs): the seat describes a program by creating `os::Process:<key>` with its argv (argv only, no shell), runs it by making the key a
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
    let r = seat.reader();
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if let Some(v) = cell(&r, eid, prop) { if v == want { return v; } }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", cell(&r, eid, prop));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_process_runs_while_it_is_a_member_of_the_running_processes() {
    let (mut seat, mut b) = rig("pr1");
    // created: only described
    seat.write("w1", "os::Process:e", "", json!({"props": json!({"argv":["/bin/echo","hi"]})}));
    wait(&mut seat, &mut b, "os::Process:e", "status", json!("created"));
    // attached: it runs
    seat.write("w2", "os::Processes:running", "members", json!(["e"]));
    wait(&mut seat, &mut b, "os::Process:e", "output", json!("hi\n"));
    wait(&mut seat, &mut b, "os::Process:e", "status", json!("exited"));
    assert_eq!(cell(&seat.reader(), "os::Process:e", "rc"), Some(json!(0)));
    assert_eq!(cell(&seat.reader(), "os::Process:e", "running"), Some(json!(false)));

    // removed from the collection: stopped, and still readable
    seat.write("w3", "os::Process:s", "", json!({"props": json!({"argv":["/bin/sleep","30"]})}));
    seat.write("w4", "os::Processes:running", "members", json!(["s"]));
    wait(&mut seat, &mut b, "os::Process:s", "status", json!("running"));
    wait(&mut seat, &mut b, "os::Processes:running", "members", json!(["s"]));
    seat.write("w5", "os::Processes:running", "members", json!([]));
    wait(&mut seat, &mut b, "os::Process:s", "status", json!("stopped"));
}

#[test]
fn a_signal_and_an_input_are_entities_attached_to_the_process() {
    let (mut seat, mut b) = rig("pr3");
    seat.write("w1", "os::Process:c", "", json!({"props": json!({"argv":["/bin/cat"]})}));
    seat.write("w2", "os::Processes:running", "members", json!(["c"]));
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
    assert!(cell(&seat.reader(), "os::Process:c", "stop_result").is_none() && cell(&seat.reader(), "os::Process:c", "signal_result").is_none());
}

#[test]
fn a_string_shell_line_is_refused() {
    let (mut seat, mut b) = rig("pr2");
    seat.write("w1", "os::Process:x", "", json!({"props": json!({"id":"1","cmd":"echo hi"})}));
    // the refusal goes back as a Res; the seat's pump records it, and no Process node is born
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(cell(&seat.reader(), "os::Process:x", "status").is_none(), "a shell string spawns nothing");
}

/// The peer says what it is (#1143): `<ns>::About:main` has a one-line `doc` and a help `text`; the text names how a program is run (creating `<ns>::Process:<key>` with an `argv` list and attaching its key to `<ns>::Processes:running`; there is no shell)
/// and where its answer lands (`output`, `rc`, `status`), so a mind that reads it knows it can run commands.
#[test]
fn the_peer_writes_its_own_doc_and_help_on_its_about_entity() {
    let (mut seat, mut b) = rig("about");
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let r = seat.reader();
    let doc = cell(&r, "os::About:main", "doc").expect("the peer publishes its doc");
    let text = cell(&r, "os::About:main", "text").expect("and its help text");
    assert!(doc.as_str().map_or(false, |d| !d.is_empty() && d.len() < 200), "one short line: {doc}");
    let t = text.as_str().unwrap_or("");
    for want in ["os::Process:", "os::Processes:running", "members", "argv", "output", "rc", "status", "no shell"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
}

#[test]
fn a_process_and_its_acts_are_made_by_writing_their_props_one_at_a_time() {
    let (mut seat, mut b) = rig("pr-props");
    // the props come one write each, `argv` in the middle: the Process exists once it has it, and the ones before and after are its spec
    seat.write("w1", "os::Process:p", "cwd", json!("/tmp"));
    seat.write("w2", "os::Process:p", "argv", json!(["/bin/sh", "-c", "read l; echo got $l"]));
    seat.write("w3", "os::Process:p", "id", json!("k1"));
    wait(&mut seat, &mut b, "os::Process:p", "status", json!("created"));
    seat.write("w4", "os::Processes:running", "members", json!(["p"]));
    wait(&mut seat, &mut b, "os::Process:p", "status", json!("running"));
    // an act is made by its first prop: the line it feeds ends the program, whose output is there once it has ended
    seat.write("w5", "os::Process:p:stdin:1", "text", json!("hello"));
    wait(&mut seat, &mut b, "os::Process:p:stdin:1", "delivered", json!(true));
    wait(&mut seat, &mut b, "os::Process:p", "output", json!("got hello\n"));
    // a signal is an act too
    seat.write("w6", "os::Process:q", "argv", json!(["/bin/sleep", "30"]));
    seat.write("w7", "os::Processes:running", "members", json!(["q"]));
    wait(&mut seat, &mut b, "os::Process:q", "status", json!("running"));
    seat.write("w8", "os::Process:q:signal:1", "signo", json!(15));
    wait(&mut seat, &mut b, "os::Process:q:signal:1", "delivered", json!(true));
}

#[test]
fn a_channel_through_the_link_is_input_reads_and_a_close_each_saying_what_the_program_said() {
    let (mut seat, mut b) = rig("pr-chan");
    seat.write("w1", "os::Process:sh", "", json!({"props": json!({"argv":["/bin/sh"]})}));
    seat.write("w2", "os::Processes:running", "members", json!(["sh"]));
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
    seat.write("w1", "os::Process:m", "", json!({"props": json!({"argv":["/bin/sleep","30"]})}));
    seat.write("w2", "os::Processes:running", "members", json!(["m", "100@5", "200@6"]));
    wait(&mut seat, &mut b, "os::Process:m", "status", json!("running"));
    let pid = cell(&seat.reader(), "os::Process:m", "pid").and_then(|p| p.as_u64()).unwrap();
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
    seat.write("w1", "os::Process:n", "", json!({"props": json!({"argv":["/bin/sleep","30"]})}));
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
