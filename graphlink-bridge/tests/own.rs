//! `graphlink-bridge own`: a shared-memory peer on a machine with no seat. The bridge makes the rings the way a seat does and listens on TCP; the tests play the unmodified peer (attach the rings,
//! make its cell table, answer the seat's hello, publish nodes as cells) and the remote (the `graphlink` tool, or a link client of this library).
#![cfg(unix)]
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use graphlink_core::frame::{Op, Target, ValBody, VERSION};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_net::Tcp;
use graphlink_shm::cells::{Cells, CellState, CellsReader, Reclaim};
use graphlink_shm::Shm;
use serde_json::{json, Value as J};

const BRIDGE: &str = env!("CARGO_BIN_EXE_graphlink-bridge");
const SPINS: u64 = 1000;
const DEPTH: usize = 8;

fn cli_bin() -> std::path::PathBuf {
    let mut p = std::path::PathBuf::from(BRIDGE);
    p.set_file_name("graphlink");
    p
}

struct Kill(Child);
impl Drop for Kill { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }

fn unique() -> u64 { static N: AtomicU64 = AtomicU64::new(0); N.fetch_add(1, Ordering::SeqCst) }
fn peer_name() -> String { format!("o{}x{}", std::process::id() % 100000, unique()) }

/// removes the region names of a peer when the test ends
struct Names(String);
impl Drop for Names { fn drop(&mut self) { for part in ["ctl", "sc", "pc"] { let _ = graphlink_shm::remove_region(&format!("/gl-{}-{part}", self.0)); } } }

fn secret_file() -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("graphlink-own-secret-{}-{}", std::process::id(), unique()));
    std::fs::write(&p, format!("{:0>64x}", (std::process::id() as u64) << 20 | unique())).unwrap();
    p
}
fn token_file(secret: &std::path::Path, ns: &str) -> std::path::PathBuf {
    let o = Command::new(cli_bin()).args(["token", "mint", "--secret-file"]).arg(secret).args(["--sub", "bridge", "--ns", ns, "--ttl", "300"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let p = std::env::temp_dir().join(format!("graphlink-own-token-{}-{}", std::process::id(), unique()));
    std::fs::write(&p, String::from_utf8_lossy(&o.stdout).trim()).unwrap();
    p
}

/// the peer's end, as a program started with `serve --peer <name> ...` plays it: attach the rings the bridge made, make its own cell table, answer the seat's hello, show nodes as cells
struct Peer { _names: Names, name: String, ctl: Shm, pc: Cells, link: Link, events: Vec<Event>, _bridge: Kill, addr: String, log: std::path::PathBuf }
impl Peer {
    fn start() -> Peer { Peer::start_with(&[]) }
    fn start_with(extra: &[&str]) -> Peer {
        let name = peer_name();
        let names = Names(name.clone());
        let log = std::env::temp_dir().join(format!("graphlink-own-log-{}-{}", std::process::id(), unique()));
        let mut bridge = Command::new(BRIDGE)
            .args(["own", "127.0.0.1:0", "--peer", &name, "--ns", "mac", "--ring", "4096", "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", &SPINS.to_string(), "--depth", &DEPTH.to_string()])
            .args(extra).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(std::fs::File::create(&log).unwrap()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(bridge.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
        let addr = line.trim().strip_prefix("listening ").unwrap_or_else(|| panic!("the first line was {line:?}")).to_string();
        // the bridge says it listens only once the rings are made: the peer attaches at once
        let ctl = Shm::attach(format!("/gl-{name}-ctl")).expect("the bridge made no control rings");
        let pc = Cells::create(format!("/gl-{name}-pc"), 16, 128, 1024, 1).unwrap();
        let mut ctl = ctl;
        let mut link = Link::new(Me { ns: "mac".into(), build: "t".into(), epoch: 1.0, support: vec![VERSION], initiator: false });
        ctl.send(&link.open()).unwrap();   // a peer says its hello on attaching, as the bridge does toward a seat
        Peer { _names: names, name, ctl, pc, link, events: vec![], _bridge: Kill(bridge), addr, log }
    }
    fn send(&mut self, ops: Vec<Op>) { let f = self.link.send(ops).expect("link open"); self.ctl.send(&f).unwrap(); }
    fn until(&mut self, ms: u64, done: impl Fn(&mut Peer) -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            while let Ok(Some(f)) = self.ctl.recv() {
                let (ev, reply) = self.link.receive(f);
                self.events.extend(ev);
                if let Some(r) = reply { self.ctl.send(&r).unwrap(); }
            }
            if done(self) { return true; }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
    /// what the bridge wrote on its standard error so far
    fn stderr(&self) -> String { std::fs::read_to_string(&self.log).unwrap_or_default() }
    fn ops(&self) -> Vec<Op> { self.events.iter().filter_map(|e| if let Event::Op(o) = e { Some(o.clone()) } else { None }).collect() }
    fn show(&mut self, id: &str, prop: &str, rev: f64, value: J) {
        self.pc.put(&format!("{id}\u{1}"), rev, &json!(true)).unwrap();
        self.pc.put(&format!("{id}\u{1}{prop}"), rev, &value).unwrap();
    }
}
fn opened(p: &mut Peer) -> bool { p.events.iter().any(|e| matches!(e, Event::Opened { .. })) }

fn watch(addr: &str, node: &str) -> (Kill, std::sync::mpsc::Receiver<String>) {
    let mut child = Command::new(cli_bin()).arg("watch").arg(addr).arg(node).stdout(Stdio::piped()).spawn().unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || for l in BufReader::new(out).lines().map_while(Result::ok) { if tx.send(l).is_err() { break; } });
    (Kill(child), rx)
}
fn line_with(rx: &std::sync::mpsc::Receiver<String>, ms: u64, want: impl Fn(&J) -> bool) -> Option<J> {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if let Ok(l) = rx.recv_timeout(Duration::from_millis(20)) { if let Ok(j) = serde_json::from_str::<J>(&l) { if want(&j) { return Some(j); } } }
    }
    None
}

/// a link client of this library standing in for the seat's side: the bridge that dials from the seat's machine
fn dial(addr: &str) -> (Tcp, Link) {
    let mut tcp = Tcp::connect(addr).expect("the bridge listens");
    let mut link = Link::new(Me { ns: "membrane".into(), build: "t".into(), epoch: 1.0, support: vec![VERSION], initiator: true });
    tcp.send(&link.open()).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if let Ok(Some(f)) = tcp.recv() {
            let (events, reply) = link.receive(f);
            if let Some(r) = reply { tcp.send(&r).unwrap(); }
            if events.iter().any(|e| matches!(e, Event::Opened { .. })) { return (tcp, link); }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the bridge never opened the link");
}

#[test]
fn the_bridge_makes_the_rings_and_says_hello_to_the_peer_as_the_seat() {
    let mut peer = Peer::start();
    // the seat's namespace is the remote's: the hello goes to the peer once a remote has dialled
    let _remote = dial(&peer.addr);
    assert!(peer.until(10000, opened), "the peer never got the seat's hello");
    let said = peer.events.iter().find_map(|e| if let Event::Opened { peer_ns, .. } = e { Some(peer_ns.clone()) } else { None });
    assert_eq!(said.as_deref(), Some("membrane"), "the peer must see the remote's namespace as the seat's");
}

#[test]
fn a_remote_subscribes_to_a_node_of_the_peer_and_gets_the_peers_cells() {
    let mut peer = Peer::start();
    peer.show("mac::Reply:1", "text", 1.0, json!("hello"));
    let (_w, lines) = watch(&peer.addr, "mac::Reply:1");
    let first = line_with(&lines, 10000, |j| j["props"]["text"] == json!("hello")).expect("the remote never got the peer's value");
    assert_eq!(first["id"], json!("mac::Reply:1"));
    peer.show("mac::Reply:1", "text", 2.0, json!("again"));
    assert!(line_with(&lines, 10000, |j| j["props"]["text"] == json!("again")).is_some(), "the changed cell never reached the remote");
}

#[test]
fn a_remote_write_reaches_the_peer_over_the_rings_and_its_receipt_goes_back() {
    let mut peer = Peer::start();
    let (mut tcp, mut link) = dial(&peer.addr);
    let f = link.send(vec![Op::Wr { wid: "w1".into(), id: "mac::Thing:1".into(), prop: "go".into(), value: json!(1) }]).unwrap();
    tcp.send(&f).unwrap();
    assert!(peer.until(10000, |p| p.ops().iter().any(|o| matches!(o, Op::Wr { id, .. } if id == "mac::Thing:1"))), "the write never reached the peer");
    peer.send(vec![Op::Res { wid: "w1".into(), refused: None }]);
    let end = Instant::now() + Duration::from_secs(10);
    let mut got = false;
    while Instant::now() < end && !got {
        if let Ok(Some(f)) = tcp.recv() {
            let (events, _) = link.receive(f);
            got = events.iter().any(|e| matches!(e, Event::Op(Op::Res { wid, refused: None }) if wid == "w1"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(got, "the receipt never went back to the remote");
}

#[test]
fn a_write_to_a_node_outside_the_peers_namespace_is_refused_and_never_reaches_the_peer() {
    let mut peer = Peer::start();
    let (mut tcp, mut link) = dial(&peer.addr);
    let f = link.send(vec![Op::Wr { wid: "w2".into(), id: "hall::Door:front".into(), prop: "locked".into(), value: json!(false) }]).unwrap();
    tcp.send(&f).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let mut refused = false;
    while Instant::now() < end && !refused {
        if let Ok(Some(f)) = tcp.recv() {
            let (events, _) = link.receive(f);
            refused = events.iter().any(|e| matches!(e, Event::Op(Op::Res { wid, refused: Some(_) }) if wid == "w2"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(refused, "the write was not refused");
    peer.until(300, |_| false);
    assert!(!peer.ops().iter().any(|o| matches!(o, Op::Wr { .. })), "a foreign write reached the peer: {:?}", peer.ops());
}

#[test]
fn what_the_peer_asks_of_the_seat_goes_to_the_remote_and_the_remotes_values_become_cells_in_the_seats_table() {
    let mut peer = Peer::start();
    let (mut tcp, mut link) = dial(&peer.addr);
    assert!(peer.until(10000, opened));
    // the peer reads a node of the seat: the subscription crosses the TCP hop
    peer.send(vec![Op::Sub { target: Target::Id("membrane::Lamp:1".into()), props: None, limit: None }]);
    let end = Instant::now() + Duration::from_secs(10);
    let mut asked = false;
    while Instant::now() < end && !asked {
        if let Ok(Some(f)) = tcp.recv() {
            let (events, reply) = link.receive(f);
            if let Some(r) = reply { tcp.send(&r).unwrap(); }
            asked = events.iter().any(|e| matches!(e, Event::Op(Op::Sub { target: Target::Id(i), .. }) if i == "membrane::Lamp:1"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(asked, "the remote never got the peer's subscription");
    let f = link.send(vec![Op::Val { id: "membrane::Lamp:1".into(), r: 1.0, t: None, rid: None, body: ValBody::Props(json!({"power": "off"})) }]).unwrap();
    tcp.send(&f).unwrap();
    // the peer reads the seat's table, as it reads a seat's cells over shared memory
    let sc = loop_attach(&format!("/gl-{}-sc", peer.name));
    let end = Instant::now() + Duration::from_secs(10);
    let mut seen = None;
    while Instant::now() < end && seen.is_none() {
        seen = sc.get("membrane::Lamp:1\u{1}power", SPINS, DEPTH).ok().flatten().filter(|c| c.state == CellState::Live).map(|c| c.value);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(seen, Some(json!("off")), "the remote's value never became a cell of the seat's table");
}

fn loop_attach(name: &str) -> CellsReader {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        match CellsReader::attach(name) { Ok(r) => return r, Err(e) => { assert!(Instant::now() < end, "cannot attach {name}: {e}"); std::thread::sleep(Duration::from_millis(5)); } }
    }
}

#[test]
fn with_a_secret_a_remote_without_a_token_is_refused_and_the_bridge_goes_on_listening() {
    let secret = secret_file();
    let mut peer = Peer::start_with(&["--secret-file", secret.to_str().unwrap()]);
    let o = Command::new(cli_bin()).args(["write", &peer.addr, "mac::Thing:1", "go", "1"]).stdout(Stdio::piped()).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("refused: auth"), "{}", String::from_utf8_lossy(&o.stdout));
    peer.until(300, |_| false);
    assert!(!peer.ops().iter().any(|o| matches!(o, Op::Wr { .. })), "a remote with no token reached the peer");
    // a token for the remote's namespace is served: the bridge was still listening
    let good = token_file(&secret, "garage");
    let out = Command::new(cli_bin()).args(["write", &peer.addr, "mac::Thing:1", "go", "1", "--ns", "garage", "--token-file", good.to_str().unwrap()]).stdout(Stdio::piped()).spawn().unwrap();
    let _out = Kill(out);
    assert!(peer.until(10000, |p| p.ops().iter().any(|o| matches!(o, Op::Wr { .. }))), "the remote with a token never reached the peer");
}

#[test]
fn the_numbers_are_the_owners_and_the_options_of_the_other_modes_are_refused() {
    let o = Command::new(BRIDGE).args(["own", "127.0.0.1:0", "--peer", "x", "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", "1000", "--depth", "8"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("--ns") && err.contains("--ring"), "{err}");
    let o = Command::new(BRIDGE).args(["own", "127.0.0.1:0", "--peer", "x", "--ns", "mac", "--ring", "4096", "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", "1000", "--depth", "8", "--seat-name", "m"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let o = Command::new(BRIDGE).args(["listen", "127.0.0.1:0", "--peer", "x", "--ns", "mac", "--ring", "4096", "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", "1000", "--depth", "8"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "--ns and --ring belong to `own` only");
}

/// the two bridges in a row, the seat's machine and the peer's machine: a seat's `connect` bridge, unchanged, dials the `own` bridge, and the seat reads the peer's node as a cell of its table
#[test]
fn a_seats_connect_bridge_reaches_a_peer_through_the_own_bridge() {
    let mut peer = Peer::start();
    peer.show("mac::Reply:9", "text", 1.0, json!("through two bridges"));
    let seat_name = peer_name();
    let _names = Names(seat_name.clone());
    let mut ctl = Shm::create(format!("/gl-{seat_name}-ctl"), 4096).unwrap();
    let _sc = Cells::create(format!("/gl-{seat_name}-sc"), 16, 64, 256, 1).unwrap();
    let mut link = Link::new(Me { ns: "membrane".into(), build: "t".into(), epoch: 1.0, support: vec![VERSION], initiator: true });
    ctl.send(&link.open()).unwrap();
    let _connect = Kill(Command::new(BRIDGE)
        .args(["connect", &peer.addr, "--peer", &seat_name, "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", &SPINS.to_string(), "--depth", &DEPTH.to_string()])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap());
    let end = Instant::now() + Duration::from_secs(10);
    let mut subscribed = false;
    let mut seen = None;
    let mut pc: Option<CellsReader> = None;
    while Instant::now() < end && seen.is_none() {
        while let Ok(Some(f)) = ctl.recv() {
            let (_, reply) = link.receive(f);
            if let Some(r) = reply { ctl.send(&r).unwrap(); }
        }
        if !subscribed && link.is_open() {
            let f = link.send(vec![Op::Sub { target: Target::Id("mac::Reply:9".into()), props: None, limit: None }]).unwrap();
            ctl.send(&f).unwrap();
            subscribed = true;
        }
        if pc.is_none() { pc = CellsReader::attach(format!("/gl-{seat_name}-pc")).ok(); }
        if let Some(r) = &pc { seen = r.get("mac::Reply:9\u{1}text", SPINS, DEPTH).ok().flatten().filter(|c| c.state == CellState::Live).map(|c| c.value); }
        peer.until(5, |_| false);
    }
    assert_eq!(seen, Some(json!("through two bridges")), "the seat never read the peer's cell through the two bridges");
}

/// the Legion's seat restarts (a deploy) and its bridge dials again: the Mac's peer (`membrama`, 19 GB to load) must still be there
#[test]
fn a_second_remote_is_served_after_the_first_went_and_the_peer_is_never_told_the_remote_went() {
    let mut peer = Peer::start();
    peer.show("mac::Reply:1", "text", 1.0, json!("hello"));
    let (first, lines) = watch(&peer.addr, "mac::Reply:1");
    assert!(line_with(&lines, 10000, |j| j["props"]["text"] == json!("hello")).is_some(), "the first remote was not served");
    assert!(peer.until(10000, opened), "the peer never got the seat's hello");
    drop(first);   // the first remote goes
    assert!(!peer.until(1500, |p| p.events.iter().any(|e| matches!(e, Event::Closed { .. } | Event::Failed { .. }))), "the peer was told the remote went");
    assert!(peer._bridge.0.try_wait().unwrap().is_none(), "the bridge ended with its first remote");
    let (_w, lines) = watch(&peer.addr, "mac::Reply:1");
    assert!(line_with(&lines, 10000, |j| j["props"]["text"] == json!("hello")).is_some(), "the second remote was not served the peer's cells");
    assert!(peer._bridge.0.try_wait().unwrap().is_none(), "the bridge ended");
}

/// the peer subscribed once (to the seat's `LlmRequest` nodes): the next remote, the seat's restarted bridge, knows nothing of it and must be told, or no request of the new connection ever reaches the peer
#[test]
fn what_the_peer_subscribed_to_is_asked_again_of_the_next_remote_and_its_values_become_cells() {
    let mut peer = Peer::start();
    let (mut tcp, mut link) = dial(&peer.addr);
    assert!(peer.until(10000, opened));
    peer.send(vec![Op::Sub { target: Target::Prefix("membrane::LlmRequest:".into()), props: None, limit: None }]);
    let got = |tcp: &mut Tcp, link: &mut Link| -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Ok(Some(f)) = tcp.recv() {
                let (events, reply) = link.receive(f);
                if let Some(r) = reply { tcp.send(&r).unwrap(); }
                if events.iter().any(|e| matches!(e, Event::Op(Op::Sub { target: Target::Prefix(p), .. }) if p == "membrane::LlmRequest:")) { return true; }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    };
    assert!(got(&mut tcp, &mut link), "the first remote never got the peer's subscription");
    drop((tcp, link));   // the seat restarts
    let (mut tcp2, mut link2) = dial(&peer.addr);
    assert!(got(&mut tcp2, &mut link2), "the next remote was never told what the peer subscribed to");
    let f = link2.send(vec![Op::Val { id: "membrane::LlmRequest:7".into(), r: 1.0, t: None, rid: None, body: ValBody::Props(json!({"model": "m"})) }]).unwrap();
    tcp2.send(&f).unwrap();
    let sc = loop_attach(&format!("/gl-{}-sc", peer.name));
    let end = Instant::now() + Duration::from_secs(10);
    let mut seen = None;
    while Instant::now() < end && seen.is_none() {
        seen = sc.get("membrane::LlmRequest:7\u{1}model", SPINS, DEPTH).ok().flatten().filter(|c| c.state == CellState::Live).map(|c| c.value);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(seen, Some(json!("m")), "the next remote's value never became a cell");
}


// ---- the table must tidy itself: a retired node gives back every cell, a cell that does not fit is told once, a failed accept ends nothing (docs/shared-memory.md 4b, docs/bridge-own.md)

/// the remote says one node (`Val`), as the seat's bridge does for each node the seat has
fn remote_says(tcp: &mut Tcp, link: &mut Link, id: &str, r: f64, body: ValBody) {
    let f = link.send(vec![Op::Val { id: id.into(), r, t: None, rid: None, body }]).unwrap();
    tcp.send(&f).unwrap();
}

#[test]
fn a_node_that_goes_gives_back_every_one_of_its_cells_so_retired_requests_never_fill_the_table() {
    // 12 slots; a request of three props takes four cells: without the cells of the props coming back the fourth request does not fit
    let mut peer = Peer::start_with(&["--slots", "12"]);
    let (mut tcp, mut link) = dial(&peer.addr);
    assert!(peer.until(10000, opened));
    let sc = loop_attach(&format!("/gl-{}-sc", peer.name));
    let state = |id: &str, prop: &str| sc.get(&format!("{id}\u{1}{prop}"), SPINS, DEPTH).ok().flatten().map(|c| c.state);
    let mut rec = Reclaim::new();
    for i in 0..12 {
        let id = format!("membrane::Req:{i}");
        remote_says(&mut tcp, &mut link, &id, (2 * i + 1) as f64, ValBody::Props(json!({"a": "x", "b": "y", "c": "z"})));
        assert!(peer.until(5000, |_| state(&id, "c") == Some(CellState::Live)), "request {i} never became cells: the table is full\n{}", peer.stderr());
        remote_says(&mut tcp, &mut link, &id, (2 * i + 2) as f64, ValBody::Gone);
        assert!(peer.until(5000, |_| ["", "a", "b", "c"].iter().all(|p| state(&id, p) == Some(CellState::Gone))), "request {i} went but not every one of its cells is Gone: {:?}", ["", "a", "b", "c"].map(|p| state(&id, p)));
        // the peer has read the table, as membrama does each turn, and says so: the bridge may take the slots back
        let seen = Reclaim::before(&sc);
        rec.after(seen, &sc, &mut peer.pc, SPINS, DEPTH).unwrap();
    }
    assert!(!peer.stderr().contains("table is full"), "{}", peer.stderr());
}

#[test]
fn a_cell_that_does_not_fit_is_told_once_not_at_every_retry() {
    let mut peer = Peer::start_with(&["--slots", "4"]);
    let (mut tcp, mut link) = dial(&peer.addr);
    assert!(peer.until(10000, opened));
    remote_says(&mut tcp, &mut link, "membrane::Req:1", 1.0, ValBody::Props(json!({"a": 1, "b": 2, "c": 3, "d": 4, "e": 5, "f": 6})));
    // the table takes four of the seven cells; the others wait for slots that are never freed here, and the bridge retries them every few milliseconds
    peer.until(1500, |_| false);
    let log = peer.stderr();
    let lines: Vec<&str> = log.lines().filter(|l| l.contains("cannot publish")).collect();
    assert!(!lines.is_empty(), "the table should have been full:\n{log}");
    let mut seen = std::collections::BTreeSet::new();
    for l in &lines { assert!(seen.insert(*l), "the same cell was told more than once ({} lines): {l}", lines.len()); }
}

/// a client that connects and resets at once: on macOS the bridge's `accept` fails (the options of the new socket are refused: `Invalid argument`)
fn connect_and_reset(addr: &str) {
    use std::os::fd::AsRawFd;
    let Ok(s) = std::net::TcpStream::connect(addr) else { return };   // a bridge that ended refuses: the assertion below says so
    let l = libc::linger { l_onoff: 1, l_linger: 0 };
    unsafe { libc::setsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_LINGER, &l as *const _ as *const libc::c_void, std::mem::size_of::<libc::linger>() as libc::socklen_t); }
    drop(s);
}

#[test]
fn a_client_that_resets_before_it_is_accepted_does_not_end_the_bridge() {
    let mut peer = Peer::start();
    for _ in 0..60 { connect_and_reset(&peer.addr); }
    std::thread::sleep(Duration::from_millis(300));
    assert!(peer._bridge.0.try_wait().unwrap().is_none(), "the bridge ended on a client that reset:\n{}", peer.stderr());
    let _remote = dial(&peer.addr);
    assert!(peer.until(10000, opened), "the next remote was not served:\n{}", peer.stderr());
}

#[test]
fn a_remote_that_goes_gives_back_every_cell_it_made_so_the_next_remote_finds_room() {
    // 12 slots; three requests of three props take all twelve; the remote goes WITHOUT retiring them (a seat that died); the next remote's request must fit once the peer has read the table
    let mut peer = Peer::start_with(&["--slots", "12"]);
    let (mut tcp, mut link) = dial(&peer.addr);
    assert!(peer.until(10000, opened));
    let sc = loop_attach(&format!("/gl-{}-sc", peer.name));
    let state = |id: &str, prop: &str| sc.get(&format!("{id}\u{1}{prop}"), SPINS, DEPTH).ok().flatten().map(|c| c.state);
    for i in 0..3 {
        let id = format!("membrane::Req:{i}");
        remote_says(&mut tcp, &mut link, &id, 1.0, ValBody::Props(json!({"a": "x", "b": "y", "c": "z"})));
        assert!(peer.until(5000, |_| state(&id, "c") == Some(CellState::Live)), "request {i} never became cells\n{}", peer.stderr());
    }
    drop(tcp);   // the remote goes, its nodes are not retired
    let mut rec = Reclaim::new();
    assert!(peer.until(5000, |_| (0..3).all(|i| ["", "a", "b", "c"].iter().all(|p| state(&format!("membrane::Req:{i}"), p) == Some(CellState::Gone)))), "the cells of the remote that went are still not Gone");
    let seen = Reclaim::before(&sc);
    rec.after(seen, &sc, &mut peer.pc, SPINS, DEPTH).unwrap();
    let (mut tcp2, mut link2) = dial(&peer.addr);
    remote_says(&mut tcp2, &mut link2, "membrane::Req:9", 1.0, ValBody::Props(json!({"a": "x", "b": "y", "c": "z"})));
    assert!(peer.until(5000, |_| state("membrane::Req:9", "c") == Some(CellState::Live)), "the next remote's request never became cells: the table is full of the one that went\n{}", peer.stderr());
}
