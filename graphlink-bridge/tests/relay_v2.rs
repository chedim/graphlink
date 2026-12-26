//! `graphlink-bridge own` in version 2 (docs/events-v2.md, docs/bridge-own.md): the bridge is a relay of events between a shared-memory peer and a remote over TCP. There is no table, so a run of request
//! nodes made and retired for as long as the bridge lives has nothing to fill: the test makes far more requests than a table of 64 slots could hold (about two requests of 29 cells).
#![cfg(unix)]
mod common;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::*;
use graphlink_core::frame::Op;
use serde_json::json;

/// an `own` bridge for namespace `mac`, a peer attached to its rings, and the address it listens on
fn own_with(extra: &[&str]) -> (Kill, std::path::PathBuf, Seat, String) {
    let name = peer_name();
    let mut args = vec!["own", "127.0.0.1:0", "--peer", name.as_str(), "--ns", "mac", "--ring", "65536"];
    args.extend(NUMBERS);
    args.extend(extra);
    let (mut b, log) = bridge(&args);
    let addr = listening(&mut b);
    let seat = Seat::attach(&name, "mac");
    (b, log, seat, addr)
}
fn run(seat: &mut Seat, remote: &mut Remote, what: &str, ms: u64, mut ok: impl FnMut(&Seat, &Remote) -> bool) {
    until(what, ms, || { seat.step(); remote.step(); ok(seat, remote) });
}

#[test]
fn a_run_of_requests_made_and_retired_far_beyond_any_table_is_answered_by_a_peer_through_the_bridge() {
    let (_b, log, mut seat, addr) = own_with(&[]);
    let mut remote = Remote::dial(&addr, "membrane");
    run(&mut seat, &mut remote, "the two links open", 5000, |s, r| s.link.is_open() && r.is_open());
    for i in 0..600u64 {
        let id = format!("membrane::LlmRequest:{i}");
        for p in ["model", "prompt", "temperature", "stream", "max"] { remote.set(&id, p, json!(format!("{p}-{i}"))); }
        run(&mut seat, &mut remote, &format!("the peer sees request {i}"), 5000, |s, _| s.side.read(&id, "prompt").is_some());
        assert_eq!(seat.side.read(&id, "prompt"), Some(json!(format!("prompt-{i}"))));
        let want = format!("mac::Reply:{i}");
        seat.side.publish(&want, "text", &json!(format!("answer-{i}")));
        run(&mut seat, &mut remote, &format!("the remote sees the answer {i}"), 5000, |_, r| r.prop(&want, "text") == Some(json!(format!("answer-{i}"))));
        remote.retire(&id);
        run(&mut seat, &mut remote, &format!("the peer sees request {i} gone"), 5000, |s, _| s.side.read(&id, "prompt").is_none());
        seat.side.retire(&want);
        run(&mut seat, &mut remote, &format!("the remote sees the answer {i} gone"), 5000, |_, r| r.replica.get(&want).is_none());
    }
    assert!(!stderr(&log).contains("full"), "the bridge said: {}", stderr(&log));
    assert!(remote.replica.is_empty() && seat.side.nodes().is_empty(), "nothing is kept of what was retired");
}

#[test]
fn what_the_peer_exports_before_the_remote_comes_is_the_remotes_first_round() {
    let (_b, _log, mut seat, addr) = own_with(&[]);
    seat.side.publish("mac::Model:0", "name", &json!("qwen"));
    let mut remote = Remote::dial(&addr, "membrane");
    run(&mut seat, &mut remote, "the remote has the peer's node", 5000, |_, r| r.prop("mac::Model:0", "name") == Some(json!("qwen")));
}

#[test]
fn a_remote_write_reaches_the_peer_over_the_rings_and_its_receipt_goes_back() {
    let (_b, _log, mut seat, addr) = own_with(&[]);
    let mut remote = Remote::dial(&addr, "membrane");
    run(&mut seat, &mut remote, "open", 5000, |s, r| s.link.is_open() && r.is_open());
    remote.send(vec![Op::Wr { wid: "w1".into(), id: "mac::Thing:1".into(), prop: "go".into(), value: json!(1) }]);
    run(&mut seat, &mut remote, "the peer got the write", 5000, |s, _| s.ops.iter().any(|o| matches!(o, Op::Wr { wid, .. } if wid == "w1")));
    seat.send(vec![Op::Res { wid: "w1".into(), refused: None }]);
    run(&mut seat, &mut remote, "the remote got the receipt", 5000, |_, r| r.ops.iter().any(|o| matches!(o, Op::Res { wid, refused: None } if wid == "w1")));
}

#[test]
fn a_write_to_a_node_outside_the_peers_namespace_is_refused_and_never_reaches_the_peer() {
    let (_b, _log, mut seat, addr) = own_with(&[]);
    let mut remote = Remote::dial(&addr, "membrane");
    run(&mut seat, &mut remote, "open", 5000, |s, r| s.link.is_open() && r.is_open());
    remote.send(vec![Op::Wr { wid: "w2".into(), id: "elsewhere::Thing:1".into(), prop: "go".into(), value: json!(1) }]);
    run(&mut seat, &mut remote, "the remote was refused", 5000, |_, r| r.ops.iter().any(|o| matches!(o, Op::Res { wid, refused: Some(_) } if wid == "w2")));
    assert!(!seat.ops.iter().any(|o| matches!(o, Op::Wr { .. })));
}

#[test]
fn what_the_remote_exports_reaches_the_peer_and_only_nodes_of_its_namespace() {
    let (_b, _log, mut seat, addr) = own_with(&[]);
    let mut remote = Remote::dial(&addr, "membrane");
    remote.set("membrane::Cfg:1", "mode", json!("on"));
    remote.set("other::Cfg:2", "mode", json!("on"));
    run(&mut seat, &mut remote, "the peer has the remote's node", 5000, |s, _| s.side.read("membrane::Cfg:1", "mode") == Some(json!("on")));
    assert_eq!(seat.side.read("other::Cfg:2", "mode"), None, "a node outside the remote's namespace crossed the bridge");
}

#[test]
fn a_second_remote_is_served_after_the_first_went_and_the_peer_is_never_told_the_remote_went() {
    let (_b, _log, mut seat, addr) = own_with(&[]);
    let mut first = Remote::dial(&addr, "membrane");
    first.set("membrane::Cfg:1", "mode", json!("on"));
    run(&mut seat, &mut first, "the peer has the first remote's node", 5000, |s, _| s.side.read("membrane::Cfg:1", "mode").is_some());
    drop(first);
    run_seat(&mut seat, "what the gone remote exported is gone to the peer", |s| s.side.read("membrane::Cfg:1", "mode").is_none());
    let mut second = Remote::dial(&addr, "membrane");
    seat.side.publish("mac::Model:0", "name", &json!("qwen"));
    run(&mut seat, &mut second, "the second remote is served", 5000, |_, r| r.prop("mac::Model:0", "name") == Some(json!("qwen")));
    assert!(!seat.ended(), "the peer was told the remote went");
}
fn run_seat(seat: &mut Seat, what: &str, mut ok: impl FnMut(&Seat) -> bool) { until(what, 5000, || { seat.step(); ok(seat) }); }

#[test]
fn with_a_secret_a_remote_without_a_token_is_refused_and_the_bridge_goes_on_listening() {
    let secret = secret_file();
    let (_b, _log, mut seat, addr) = own_with(&["--allow-remote", "--secret-file", secret.to_str().unwrap()]);
    let mut bare = Remote::dial(&addr, "garage");
    run(&mut seat, &mut bare, "the remote without a token is refused", 5000, |_, r| r.said_bye());
    assert!(!seat.ops.iter().any(|o| matches!(o, Op::Wr { .. })), "a remote with no token reached the peer");
    let tf = token_file(&secret, "garage");
    let mut good = Remote::dial_with_token(&addr, "garage", std::fs::read_to_string(&tf).unwrap().trim());
    seat.side.publish("mac::Model:0", "name", &json!("qwen"));
    run(&mut seat, &mut good, "the remote with a token is served", 5000, |_, r| r.prop("mac::Model:0", "name") == Some(json!("qwen")));
}

#[test]
fn the_numbers_are_the_owners_and_the_options_of_the_other_modes_are_refused() {
    let o = Command::new(BRIDGE).args(["own", "127.0.0.1:0", "--peer", "x"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("--queue-bytes") && err.contains("--window"), "{err}");
    let o = Command::new(BRIDGE).args(["own", "127.0.0.1:0", "--peer", "x", "--ns", "mac", "--ring", "4096"]).args(NUMBERS).args(["--seek", "a", "--seek-ttl", "1"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let o = Command::new(BRIDGE).args(["listen", "127.0.0.1:0", "--peer", "x", "--ns", "mac", "--ring", "4096"]).args(NUMBERS).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "--ns and --ring belong to `own` only");
    let o = Command::new(BRIDGE).args(["connect", "127.0.0.1:1", "--peer", "x", "--queue-bytes", "1"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "the four numbers go together");
    let o = Command::new(BRIDGE).args(["connect", "127.0.0.1:1", "--peer", "x", "--slots", "64"]).args(NUMBERS).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "the cell table's numbers are gone");
}

fn connect_and_reset(addr: &str) {
    use std::os::fd::AsRawFd;
    let Ok(s) = std::net::TcpStream::connect(addr) else { return };   // a bridge that ended refuses: the assertion below says so
    let l = libc::linger { l_onoff: 1, l_linger: 0 };
    unsafe { libc::setsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_LINGER, &l as *const _ as *const libc::c_void, std::mem::size_of::<libc::linger>() as libc::socklen_t); }
    drop(s);
}

#[test]
fn a_client_that_resets_before_it_is_accepted_does_not_end_the_bridge() {
    let (mut b, log, mut seat, addr) = own_with(&[]);
    for _ in 0..60 { connect_and_reset(&addr); }
    std::thread::sleep(Duration::from_millis(300));
    assert!(b.0.try_wait().unwrap().is_none(), "the bridge ended on a client that reset:\n{}", stderr(&log));
    let mut remote = Remote::dial(&addr, "membrane");
    seat.side.publish("mac::Model:0", "name", &json!("qwen"));
    run(&mut seat, &mut remote, "the next remote was served", 10000, |_, r| r.prop("mac::Model:0", "name").is_some());
}
