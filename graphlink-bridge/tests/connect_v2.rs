//! The bridge toward a seat over the control rings and toward a remote over TCP, in version 2 (docs/events-v2.md): `connect` dials the remote, `listen` waits for it. The tests play the seat as the seat's
//! peer driver does (make the rings, say hello as the initiator, own and replicate over them) and the remote as a v2 owner and replica over TCP.
#![cfg(unix)]
mod common;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use graphlink_core::frame::{Op, V2, V3};
use graphlink_core::link::Event;
use serde_json::json;

/// a seat whose bridge dials a remote of namespace `kitchen` the test plays; returns when both links are open
fn connected(extra: &[&str]) -> (Kill, std::path::PathBuf, Seat, Remote) {
    let (l, addr) = Remote::listen();
    let mut seat = Seat::make("membrane");
    let mut args = vec!["connect", addr.as_str(), "--peer", seat.name.as_str()];
    args.extend(NUMBERS);
    args.extend(extra);
    let (b, log) = bridge(&args);
    let mut remote = Remote::accept(&l, "kitchen");
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !(seat.link.is_open() && remote.is_open()) { seat.step(); remote.step(); std::thread::sleep(Duration::from_millis(1)); }
    assert!(seat.link.is_open() && remote.is_open(), "both links open: seat {} ({:?}) remote {} ({:?}) bridge said: {}", seat.link.is_open(), seat.events, remote.is_open(), remote.events, stderr(&log));
    (b, log, seat, remote)
}
/// a seat whose bridge listens; the remote dials it
fn listening_bridge(extra: &[&str]) -> (Kill, std::path::PathBuf, Seat, String) {
    let seat = Seat::make("membrane");
    let mut args = vec!["listen", "127.0.0.1:0", "--peer", seat.name.as_str()];
    args.extend(NUMBERS);
    args.extend(extra);
    let (mut b, log) = bridge(&args);
    let addr = listening(&mut b);
    (b, log, seat, addr)
}
fn run(seat: &mut Seat, remote: &mut Remote, what: &str, ms: u64, mut ok: impl FnMut(&Seat, &Remote) -> bool) { until(what, ms, || { seat.step(); remote.step(); ok(seat, remote) }); }
fn exits(b: &mut Kill, what: &str) { let end = Instant::now() + Duration::from_secs(10); while Instant::now() < end { if b.0.try_wait().unwrap().is_some() { return; } std::thread::sleep(Duration::from_millis(10)); } panic!("{what}"); }

#[test]
fn the_remotes_exports_arrive_as_the_seats_replica_and_a_node_outside_its_namespace_never_does() {
    let (_b, _log, mut seat, mut remote) = connected(&[]);
    remote.set("kitchen::Lamp:desk", "power", json!("off"));
    remote.set("hall::Door:front", "locked", json!(true));
    run(&mut seat, &mut remote, "the seat has the lamp", 5000, |s, _| s.side.read("kitchen::Lamp:desk", "power") == Some(json!("off")));
    assert_eq!(seat.side.read("hall::Door:front", "locked"), None);
}

#[test]
fn what_the_seat_exports_reaches_the_remote_and_a_node_the_remote_retires_goes_gone_to_the_seat() {
    let (_b, _log, mut seat, mut remote) = connected(&[]);
    seat.side.publish("membrane::Thing:1", "go", &json!(1));
    run(&mut seat, &mut remote, "the remote has the seat's node", 5000, |_, r| r.prop("membrane::Thing:1", "go") == Some(json!(1)));
    remote.set("kitchen::Lamp:desk", "power", json!("on"));
    run(&mut seat, &mut remote, "the seat has the lamp", 5000, |s, _| s.side.read("kitchen::Lamp:desk", "power").is_some());
    remote.retire("kitchen::Lamp:desk");
    run(&mut seat, &mut remote, "the lamp is gone to the seat", 5000, |s, _| s.side.read("kitchen::Lamp:desk", "power").is_none());
}

#[test]
fn a_seat_write_goes_to_the_remote_and_its_receipt_comes_back_and_a_write_outside_the_remotes_namespace_is_refused() {
    let (_b, _log, mut seat, mut remote) = connected(&[]);
    seat.send(vec![Op::Wr { wid: "w1".into(), id: "kitchen::Lamp:desk".into(), prop: "power".into(), value: json!("on") }]);
    run(&mut seat, &mut remote, "the remote got the write", 5000, |_, r| r.ops.iter().any(|o| matches!(o, Op::Wr { wid, .. } if wid == "w1")));
    remote.send(vec![Op::Res { wid: "w1".into(), refused: None }]);
    run(&mut seat, &mut remote, "the seat got the receipt", 5000, |s, _| s.ops.iter().any(|o| matches!(o, Op::Res { wid, refused: None } if wid == "w1")));
    seat.send(vec![Op::Wr { wid: "w2".into(), id: "hall::Door:front".into(), prop: "locked".into(), value: json!(false) }]);
    run(&mut seat, &mut remote, "the seat was refused", 5000, |s, _| s.ops.iter().any(|o| matches!(o, Op::Res { wid, refused: Some(_) } if wid == "w2")));
    assert!(!remote.ops.iter().any(|o| matches!(o, Op::Wr { wid, .. } if wid == "w2")));
}

#[test]
fn a_remote_write_to_a_seat_node_reaches_the_seat_and_one_outside_the_seats_namespace_is_refused() {
    let (_b, _log, mut seat, mut remote) = connected(&[]);
    remote.send(vec![Op::Wr { wid: "r1".into(), id: "membrane::Lamp:1".into(), prop: "power".into(), value: json!("on") }]);
    run(&mut seat, &mut remote, "the seat got the write", 5000, |s, _| s.ops.iter().any(|o| matches!(o, Op::Wr { wid, .. } if wid == "r1")));
    seat.send(vec![Op::Res { wid: "r1".into(), refused: None }]);
    run(&mut seat, &mut remote, "the remote got the receipt", 5000, |_, r| r.ops.iter().any(|o| matches!(o, Op::Res { wid, refused: None } if wid == "r1")));
    remote.send(vec![Op::Wr { wid: "r2".into(), id: "elsewhere::Lamp:1".into(), prop: "power".into(), value: json!("on") }]);
    run(&mut seat, &mut remote, "the remote was refused", 5000, |_, r| r.ops.iter().any(|o| matches!(o, Op::Res { wid, refused: Some(_) } if wid == "r2")));
}

#[test]
fn a_remote_write_of_a_bare_id_is_a_write_of_a_seat_node() {
    // the seat's own nodes are the bare ids (`Lamp:desk`) and the ids under its namespace: a bare id from the remote is the seat's, as before protocol v2
    let (_b, _log, mut seat, mut remote) = connected(&[]);
    remote.send(vec![Op::Wr { wid: "r3".into(), id: "Lamp:desk".into(), prop: "power".into(), value: json!("on") }]);
    run(&mut seat, &mut remote, "the seat got the write", 5000, |s, _| s.ops.iter().any(|o| matches!(o, Op::Wr { wid, id, .. } if wid == "r3" && id == "Lamp:desk")));
}

#[test]
fn rows_of_a_page_outside_the_remotes_namespace_are_dropped_and_the_page_reaches_the_seat() {
    let (_b, _log, mut seat, mut remote) = connected(&[]);
    remote.send(vec![Op::Page { qid: "q".into(), rows: vec![json!({"id": "kitchen::Lamp:desk"}), json!({"id": "hall::Door:front"})], next: None, total: None }]);
    run(&mut seat, &mut remote, "the seat got the page", 5000, |s, _| s.ops.iter().any(|o| matches!(o, Op::Page { .. })));
    let rows = seat.ops.iter().find_map(|o| if let Op::Page { rows, .. } = o { Some(rows.clone()) } else { None }).unwrap();
    assert_eq!(rows, vec![json!({"id": "kitchen::Lamp:desk"})]);
}

#[test]
fn when_the_remote_goes_away_the_bridge_tells_the_seat_and_ends() {
    let (mut b, _log, mut seat, remote) = connected(&[]);
    drop(remote);
    until("the seat was never told", 10000, || { seat.step(); seat.ended() });
    exits(&mut b, "the bridge did not end when the remote went");
}

#[test]
fn when_the_seat_closes_its_end_the_bridge_ends() {
    let (mut b, _log, seat, _remote) = connected(&[]);
    drop(seat);
    exits(&mut b, "the bridge did not end when the seat closed its end");
}

#[test]
fn a_listen_address_that_is_not_loopback_is_refused_unless_it_is_asked_for_and_asking_needs_a_secret() {
    let o = Command::new(BRIDGE).args(["listen", "0.0.0.0:0", "--peer", "x"]).args(NUMBERS).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--allow-remote"), "{}", String::from_utf8_lossy(&o.stderr));
    let o = Command::new(BRIDGE).args(["listen", "0.0.0.0:0", "--peer", "x", "--allow-remote"]).args(NUMBERS).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--secret-file"), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn seek_and_seek_ttl_go_together() {
    let o = Command::new(BRIDGE).args(["connect", "127.0.0.1:1", "--peer", "x", "--seek", "kitchen"]).args(NUMBERS).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--seek-ttl"), "{}", String::from_utf8_lossy(&o.stderr));
}

// ---- tokens ----------------------------------------------------------------------------------------------------------------------------------

#[test]
fn the_bridge_puts_the_token_it_was_given_in_its_hello_to_the_seat_and_the_remote_token_in_its_hello_to_the_remote() {
    let secret = secret_file();
    let seat_token = token_file(&secret, "kitchen");
    let remote_token = token_file(&secret, "membrane");
    let (_b, _log, seat, remote) = connected(&["--token-file", seat_token.to_str().unwrap(), "--remote-token-file", remote_token.to_str().unwrap()]);
    let seen = |evs: &[Event]| evs.iter().find_map(|e| if let Event::Opened { peer_token, .. } = e { peer_token.clone() } else { None });
    assert_eq!(seen(&seat.events).as_deref(), Some(std::fs::read_to_string(&seat_token).unwrap().trim()));
    assert_eq!(seen(&remote.events).as_deref(), Some(std::fs::read_to_string(&remote_token).unwrap().trim()));
}

#[test]
fn a_listening_bridge_with_a_secret_refuses_a_remote_without_a_token_and_goes_on_listening() {
    let secret = secret_file();
    let (_b, _log, mut seat, addr) = listening_bridge(&["--allow-remote", "--secret-file", secret.to_str().unwrap()]);
    let mut bare = Remote::dial(&addr, "garage");
    until("the remote without a token is refused", 10000, || { seat.step(); bare.step(); bare.said_bye() });
    assert!(!seat.opened(), "a remote with no token reached the seat");
    let tf = token_file(&secret, "garage");
    let mut good = Remote::dial_with_token(&addr, "garage", std::fs::read_to_string(&tf).unwrap().trim());
    good.set("garage::Door:1", "locked", json!(true));
    run(&mut seat, &mut good, "the remote with a token is served", 10000, |s, _| s.side.read("garage::Door:1", "locked") == Some(json!(true)));
}

// ---- TLS -------------------------------------------------------------------------------------------------------------------------------------

fn tls_dir(tag: &str) -> std::path::PathBuf { std::env::temp_dir().join(format!("graphlink-bridge-tls-{tag}-{}-{}", std::process::id(), unique())) }

#[test]
fn a_listening_bridge_makes_its_certificate_and_a_remote_that_trusts_it_reaches_the_seat_but_a_plain_one_or_one_trusting_another_never_does() {
    let d = tls_dir("listen");
    let (_b, _log, mut seat, addr) = listening_bridge(&["--tls-dir", d.to_str().unwrap()]);
    assert!(d.join("cert.pem").is_file() && d.join("key.pem").is_file(), "the bridge makes its certificate before it says it listens");
    let other = tls_dir("other");
    graphlink_net::tls::make_certs(&other, &["127.0.0.1".to_string(), "localhost".to_string()]).unwrap();
    let wrong = graphlink_net::tls::TlsClient::trusting(&other.join("cert.pem")).unwrap();
    let mut stranger = Remote::from_tcp(graphlink_net::Tcp::connect_tls(addr.as_str(), "127.0.0.1", &wrong).unwrap(), "kitchen", true);
    let mut plain = Remote::dial(&addr, "kitchen");
    for _ in 0..200 { seat.step(); stranger.step(); plain.step(); std::thread::sleep(Duration::from_millis(5)); }
    assert!(!seat.opened(), "a remote the bridge does not serve reached the seat");
    let mine = graphlink_net::tls::TlsClient::trusting(&d.join("cert.pem")).unwrap();
    let mut remote = Remote::from_tcp(graphlink_net::Tcp::connect_tls(addr.as_str(), "127.0.0.1", &mine).unwrap(), "kitchen", true);
    remote.set("kitchen::Lamp:desk", "power", json!("on"));
    run(&mut seat, &mut remote, "a remote that trusts the certificate is served", 10000, |s, _| s.side.read("kitchen::Lamp:desk", "power") == Some(json!("on")));
}

#[test]
fn a_connecting_bridge_checks_the_remotes_certificate() {
    let d = tls_dir("remote");
    graphlink_net::tls::make_certs(&d, &["127.0.0.1".to_string(), "localhost".to_string()]).unwrap();
    let l = graphlink_net::Listener::bind("127.0.0.1:0").unwrap().with_tls(graphlink_net::tls::TlsServer::from_files(&d.join("cert.pem"), &d.join("key.pem")).unwrap());
    let addr = l.local_addr().unwrap().to_string();
    let mut seat = Seat::make("membrane");
    let cert = d.join("cert.pem");
    let mut args = vec!["connect", addr.as_str(), "--peer", seat.name.as_str(), "--tls-cert", cert.to_str().unwrap()];
    args.extend(NUMBERS);
    let (_b, _log) = bridge(&args);
    let mut remote = Remote::accept(&l, "kitchen");
    run(&mut seat, &mut remote, "the links open over TLS", 10000, |s, r| s.link.is_open() && r.is_open());
}

// ---- the bridge's life ------------------------------------------------------------------------------------------------------------------------

#[test]
fn a_bridge_told_to_die_with_its_parent_ends_when_its_parent_is_gone() {
    let (l, addr) = Remote::listen();
    let mut seat = Seat::make("membrane");
    let nums = NUMBERS.join(" ");
    // a shell starts the bridge in the background, prints its pid, stays a moment and exits: the bridge is orphaned (it names the shell as its parent, as a supervising seat names itself)
    let cmd = format!("GRAPHLINK_PARENT=$$ {BRIDGE} connect {addr} --peer {} {nums} --die-with-parent >/dev/null 2>&1 </dev/null & echo $!; sleep 1", seat.name);
    let mut shell = Command::new("sh").arg("-c").arg(cmd).stdout(Stdio::piped()).spawn().unwrap();
    let mut first = String::new();
    BufReader::new(shell.stdout.as_mut().unwrap()).read_line(&mut first).unwrap();
    let pid: i32 = first.trim().parse().expect("the shell printed the bridge's pid");
    let mut remote = Remote::accept(&l, "kitchen");
    until("the bridge never opened its link", 10000, || { seat.step(); remote.step(); seat.link.is_open() });
    let _ = shell.wait();   // the parent is gone now
    let alive = |pid: i32| Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().map_or(false, |s| s.success());
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && alive(pid) { std::thread::sleep(Duration::from_millis(20)); }
    let still = alive(pid);
    if still { let _ = Command::new("kill").arg(pid.to_string()).status(); }
    assert!(!still, "the orphaned bridge is still running");
}

#[test]
fn a_bridge_told_to_seek_reaches_its_namespace_through_a_router() {
    let (l, addr) = Remote::listen();
    let mut seat = Seat::make("membrane");
    let mut args = vec!["connect", addr.as_str(), "--peer", seat.name.as_str(), "--seek", "kitchen", "--seek-ttl", "8"];
    args.extend(NUMBERS);
    let (_b, _log) = bridge(&args);
    // the router fronts `kitchen`: it speaks the versions the seek needs and answers as the namespace it fronts
    let mut front = Remote::accept_with(&l, "kitchen", vec![V2, V3]);
    run(&mut seat, &mut front, "the links open", 10000, |s, r| s.link.is_open() && r.is_open());
    let seek = front.events.iter().find_map(|e| if let Event::Opened { peer_seek, .. } = e { peer_seek.clone() } else { None });
    assert_eq!(seek.map(|s| s.ns), Some("kitchen".to_string()), "the bridge's hello carries the seek");
    let ns = seat.events.iter().find_map(|e| if let Event::Opened { peer_ns, .. } = e { Some(peer_ns.clone()) } else { None });
    assert_eq!(ns.as_deref(), Some("kitchen"), "the seat sees the namespace the router fronts");
}
