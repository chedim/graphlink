//! The bridge, toward a seat over shared memory and toward a remote peer over TCP. The tests play the seat as the seat's peer driver does: make the control rings and the seat's cell table, run a
//! Link over the rings as the initiator, and read the bridge's cell table; the remote is the `graphlink` tool serving a file of nodes (built by the same workspace: `cargo test --workspace`).
#![cfg(unix)]
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use graphlink_core::frame::{Frame, Op, QueryBy, Seek, Target, VERSION, V3};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_shm::cells::{Cells, CellState, CellsReader};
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
/// a peer name short enough for a region name (the longest is `/gl-<name>-ctl`, 31 bytes at most)
fn peer_name() -> String { format!("b{}x{}", std::process::id() % 100000, unique()) }

/// removes the region names of a peer when the test ends
struct Names(String);
impl Drop for Names { fn drop(&mut self) { for part in ["ctl", "sc", "pc"] { let _ = graphlink_shm::remove_region(&format!("/gl-{}-{part}", self.0)); } } }

struct Serve { _child: Kill, addr: String }
fn nodes_file() -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("graphlink-bridge-{}-{}.json", std::process::id(), unique()));
    std::fs::write(&p, json!({"kitchen::Lamp:desk": {"power": "off", "level": 3}, "hall::Door:front": {"locked": true}}).to_string()).unwrap();
    p
}
fn serve() -> Serve { serve_with(&[]) }
fn serve_with(extra: &[&str]) -> Serve {
    let mut child = Command::new(cli_bin()).args(["serve", "127.0.0.1:0", "--ns", "kitchen", "--nodes"]).arg(nodes_file()).args(extra).stdout(Stdio::piped()).spawn()
        .expect("the `graphlink` tool is not built: run `cargo test --workspace`");
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    Serve { addr: line.trim().strip_prefix("listening ").unwrap().to_string(), _child: Kill(child) }
}

/// the seat's end: the control rings and the seat's cell table made, a Link as the initiator, and the bridge's cell table to read once the bridge has made it
struct Seat { _names: Names, name: String, ctl: Shm, sc: Cells, link: Link, events: Vec<Event>, bridge: Option<Kill>, pc: Option<CellsReader> }
impl Seat {
    fn start(remote: &Serve) -> Seat { Seat::start_with(remote, &[]) }
    fn start_with(remote: &Serve, extra: &[&str]) -> Seat { Seat::start_at(&remote.addr, extra) }
    /// the bridge connects to `addr` (a remote, or a router when `--seek` is given); the seat's rings and cell table are made as always
    fn start_at(addr: &str, extra: &[&str]) -> Seat {
        let name = peer_name();
        let names = Names(name.clone());
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 4096).unwrap();
        let sc = Cells::create(format!("/gl-{name}-sc"), 16, 64, 256, 1).unwrap();
        let mut link = Link::new(Me { ns: "membrane".into(), build: "t".into(), epoch: 1.0, support: vec![VERSION], initiator: true });
        ctl.send(&link.open()).unwrap();
        let bridge = Command::new(BRIDGE)
            .args(["connect", addr, "--peer", &name, "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", &SPINS.to_string(), "--depth", &DEPTH.to_string()]).args(extra)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        Seat { _names: names, name, ctl, sc, link, events: vec![], bridge: Some(Kill(bridge)), pc: None }
    }
    /// the bridge listens (loopback, an ephemeral port); returns the seat and the address it prints
    fn start_listening() -> (Seat, String) { Seat::start_listening_with(&[]) }
    fn start_listening_with(extra: &[&str]) -> (Seat, String) {
        let name = peer_name();
        let names = Names(name.clone());
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 4096).unwrap();
        let sc = Cells::create(format!("/gl-{name}-sc"), 16, 64, 256, 1).unwrap();
        let mut link = Link::new(Me { ns: "membrane".into(), build: "t".into(), epoch: 1.0, support: vec![VERSION], initiator: true });
        ctl.send(&link.open()).unwrap();
        let mut bridge = Command::new(BRIDGE)
            .args(["listen", "127.0.0.1:0", "--peer", &name, "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", &SPINS.to_string(), "--depth", &DEPTH.to_string()]).args(extra)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(bridge.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
        let addr = line.trim().strip_prefix("listening ").unwrap_or_else(|| panic!("the first line was {line:?}")).to_string();
        (Seat { _names: names, name, ctl, sc, link, events: vec![], bridge: Some(Kill(bridge)), pc: None }, addr)
    }
    fn send(&mut self, ops: Vec<Op>) { let f = self.link.send(ops).expect("link open"); self.ctl.send(&f).unwrap(); }
    fn until(&mut self, ms: u64, done: impl Fn(&mut Seat) -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            while let Ok(Some(f)) = self.ctl.recv() {
                let (ev, reply) = self.link.receive(f);
                self.events.extend(ev);
                if let Some(r) = reply { self.ctl.send(&r).unwrap(); }
            }
            if self.pc.is_none() { self.pc = CellsReader::attach(format!("/gl-{}-pc", self.name)).ok(); }
            if done(self) { return true; }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
    fn cell(&self, key: &str) -> Option<J> {
        let c = self.pc.as_ref()?.get(key, SPINS, DEPTH).ok()??;
        if c.state == CellState::Live { Some(c.value) } else { None }
    }
    fn ops(&self) -> Vec<Op> { self.events.iter().filter_map(|e| if let Event::Op(o) = e { Some(o.clone()) } else { None }).collect() }
    /// what the bridge said on its standard error, for a failure message (this ends the bridge)
    fn stderr(&mut self) -> String {
        let mut s = String::new();
        if let Some(b) = self.bridge.as_mut() { let _ = b.0.kill(); let _ = b.0.wait(); if let Some(e) = b.0.stderr.as_mut() { let _ = e.read_to_string(&mut s); } }
        s
    }
}
fn opened(s: &mut Seat) -> bool { s.events.iter().any(|e| matches!(e, Event::Opened { .. })) }
fn key(id: &str, prop: &str) -> String { format!("{id}\u{1}{prop}") }

#[test]
fn the_seat_sees_the_bridge_as_the_remote_and_the_remotes_values_arrive_as_cells() {
    let remote = serve();
    let mut seat = Seat::start(&remote);
    assert!(seat.until(10000, opened), "the bridge never opened toward the seat: {}", seat.stderr());
    // the bridge says who the remote is: the seat sees the remote's own namespace
    let ns = seat.events.iter().find_map(|e| if let Event::Opened { peer_ns, .. } = e { Some(peer_ns.clone()) } else { None }).unwrap();
    assert_eq!(ns, "kitchen");
    seat.send(vec![Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None }]);
    assert!(seat.until(10000, |s| s.cell(&key("kitchen::Lamp:desk", "power")) == Some(json!("off"))), "no cell: {}", seat.stderr());
    assert_eq!(seat.cell(&key("kitchen::Lamp:desk", "")), Some(json!(true)), "the node's own cell says it is live");
    assert_eq!(seat.cell(&key("kitchen::Lamp:desk", "level")), None, "only the props asked for are written");
}

#[test]
fn a_write_goes_to_the_remote_and_its_receipt_and_the_new_value_come_back() {
    let remote = serve();
    let mut seat = Seat::start(&remote);
    assert!(seat.until(10000, opened));
    seat.send(vec![Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None }]);
    assert!(seat.until(10000, |s| s.cell(&key("kitchen::Lamp:desk", "power")).is_some()));
    seat.send(vec![Op::Wr { wid: "w1".into(), id: "kitchen::Lamp:desk".into(), prop: "power".into(), value: json!("on") }]);
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Res { wid, refused: None } if wid == "w1"))), "no receipt: {}", seat.stderr());
    assert!(seat.until(10000, |s| s.cell(&key("kitchen::Lamp:desk", "power")) == Some(json!("on"))), "the pushed value never reached the cell");
}

#[test]
fn a_node_outside_the_remotes_namespace_never_becomes_a_cell() {
    let remote = serve();   // owns kitchen::..., its file also holds hall::Door:front
    let mut seat = Seat::start(&remote);
    assert!(seat.until(10000, opened));
    seat.send(vec![Op::Sub { target: Target::Prefix(String::new()), props: None, limit: None }]);
    assert!(seat.until(10000, |s| s.cell(&key("kitchen::Lamp:desk", "power")).is_some()));
    seat.until(500, |_| false);
    assert_eq!(seat.cell(&key("hall::Door:front", "locked")), None, "the bridge let a foreign node through");
    assert_eq!(seat.cell(&key("hall::Door:front", "")), None);
}

#[test]
fn rows_of_a_page_outside_the_remotes_namespace_are_dropped_and_the_page_reaches_the_seat() {
    let remote = serve();
    let mut seat = Seat::start(&remote);
    assert!(seat.until(10000, opened));
    seat.send(vec![Op::Query { qid: "q".into(), by: QueryBy::Prefix(String::new()), after: None, limit: None }]);
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Page { .. }))), "{}", seat.stderr());
    let rows: Vec<J> = seat.ops().iter().filter_map(|o| if let Op::Page { rows, .. } = o { Some(rows.clone()) } else { None }).flatten().collect();
    assert_eq!(rows, vec![json!({"id": "kitchen::Lamp:desk"})], "{rows:?}");
}

#[test]
fn a_node_the_remote_does_not_have_becomes_a_gone_cell() {
    let remote = serve();
    let mut seat = Seat::start(&remote);
    assert!(seat.until(10000, opened));
    seat.send(vec![Op::Read { id: "kitchen::Lamp:nowhere".into(), props: vec![], rid: "r1".into() }]);
    let k = key("kitchen::Lamp:nowhere", "");
    let gone = |s: &mut Seat| s.pc.as_ref().and_then(|p| p.get(&k, SPINS, DEPTH).ok().flatten()).map_or(false, |c| c.state == CellState::Gone);
    assert!(seat.until(10000, gone), "{}", seat.stderr());
}

#[test]
fn when_the_remote_goes_away_the_bridge_tells_the_seat_and_ends() {
    let remote = serve();
    let mut seat = Seat::start(&remote);
    assert!(seat.until(10000, opened));
    drop(remote);
    assert!(seat.until(10000, |s| s.ctl.is_closed() || s.events.iter().any(|e| matches!(e, Event::Closed { .. }))), "the seat was never told");
    let end = Instant::now() + Duration::from_secs(10);
    let mut b = seat.bridge.take().unwrap();
    while Instant::now() < end { if b.0.try_wait().unwrap().is_some() { return; } std::thread::sleep(Duration::from_millis(10)); }
    panic!("the bridge did not end when the remote went");
}

#[test]
fn when_the_seat_closes_its_end_the_bridge_ends() {
    let remote = serve();
    let mut seat = Seat::start(&remote);
    assert!(seat.until(10000, opened));
    let mut b = seat.bridge.take().unwrap();
    drop(seat);   // the seat's ends close
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end { if b.0.try_wait().unwrap().is_some() { return; } std::thread::sleep(Duration::from_millis(10)); }
    panic!("the bridge did not end when the seat closed its end");
}

#[test]
fn a_missing_option_is_named_and_exits_2() {
    let o = Command::new(BRIDGE).args(["connect", "127.0.0.1:1", "--peer", "x"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--slots"), "{}", String::from_utf8_lossy(&o.stderr));
}

// ---- a remote reaching the seat: the bridge listens (or the remote subscribes through a connection the bridge made) ----------------------------------

fn watch(addr: &str, args: &[&str]) -> (Kill, std::sync::mpsc::Receiver<String>) {
    let mut child = Command::new(cli_bin()).arg("watch").arg(addr).args(args).stdout(Stdio::piped()).spawn().unwrap();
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

#[test]
fn a_remote_that_connects_to_a_listening_bridge_subscribes_to_a_seat_node_and_gets_its_cells() {
    let (mut seat, addr) = Seat::start_listening();
    let (_w, lines) = watch(&addr, &["membrane::Lamp:1"]);
    // the bridge passes the subscription to the seat, which answers it by writing cells
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Sub { target: Target::Id(i), .. } if i == "membrane::Lamp:1"))), "the seat never saw the subscription: {}", seat.stderr());
    let sc = &mut seat.sc;
    sc.put("membrane::Lamp:1\u{1}", 1.0, &json!(true)).unwrap();
    sc.put("membrane::Lamp:1\u{1}power", 1.0, &json!("off")).unwrap();
    let first = line_with(&lines, 10000, |j| j["props"]["power"] == json!("off")).expect("the remote never got the value");
    assert_eq!(first["id"], json!("membrane::Lamp:1"));
    // a change of a cell reaches the remote as a new value
    seat.sc.put("membrane::Lamp:1\u{1}power", 2.0, &json!("on")).unwrap();
    assert!(line_with(&lines, 10000, |j| j["props"]["power"] == json!("on")).is_some(), "the changed value never reached the remote");
}

#[test]
fn a_gone_cell_reaches_the_remote_as_gone() {
    let (mut seat, addr) = Seat::start_listening();
    let (_w, lines) = watch(&addr, &["membrane::Lamp:2"]);
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Sub { .. }))));
    seat.sc.mark("membrane::Lamp:2\u{1}", 1.0, CellState::Gone, "").unwrap();
    assert!(line_with(&lines, 10000, |j| j["gone"] == json!(true)).is_some(), "the remote was never told the node is gone");
}

#[test]
fn a_subscription_to_a_node_outside_the_seats_namespace_is_not_passed_on() {
    let (mut seat, addr) = Seat::start_listening();
    let (_w, _lines) = watch(&addr, &["hall::Door:front"]);
    seat.until(1000, |_| false);
    assert!(!seat.ops().iter().any(|o| matches!(o, Op::Sub { .. })), "the bridge passed a foreign subscription to the seat: {:?}", seat.ops());
}

#[test]
fn a_remote_write_goes_to_the_seat_and_the_seats_receipt_goes_back() {
    let (mut seat, addr) = Seat::start_listening();
    let out = Command::new(cli_bin()).args(["write", &addr, "membrane::Lamp:1", "power", "\"on\""]).stdout(Stdio::piped()).spawn().unwrap();
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Wr { .. }))), "{}", seat.stderr());
    let wid = seat.ops().iter().find_map(|o| if let Op::Wr { wid, .. } = o { Some(wid.clone()) } else { None }).unwrap();
    seat.send(vec![Op::Res { wid, refused: None }]);
    let o = out.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "ok");
}

#[test]
fn a_remote_write_to_a_node_outside_the_seats_namespace_is_refused_by_the_bridge() {
    let (mut seat, addr) = Seat::start_listening();
    let o = Command::new(cli_bin()).args(["write", &addr, "hall::Door:front", "locked", "false"]).stdout(Stdio::piped()).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("refused:"), "{}", String::from_utf8_lossy(&o.stdout));
    assert!(!seat.ops().iter().any(|o| matches!(o, Op::Wr { .. })));
    seat.until(100, |_| false);
}

#[test]
fn a_listen_address_that_is_not_loopback_is_refused_unless_it_is_asked_for() {
    let o = Command::new(BRIDGE).args(["listen", "0.0.0.0:0", "--peer", "x", "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", "1", "--depth", "1"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--allow-remote"), "{}", String::from_utf8_lossy(&o.stderr));
}

// ---- tokens ------------------------------------------------------------------------------------------------------------------------------------

fn secret_file() -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("graphlink-bridge-secret-{}-{}", std::process::id(), unique()));
    std::fs::write(&p, format!("{:0>64x}", (std::process::id() as u64) << 20 | unique())).unwrap();
    p
}
fn token_file(secret: &std::path::Path, ns: &str) -> std::path::PathBuf {
    let o = Command::new(cli_bin()).args(["token", "mint", "--secret-file"]).arg(secret).args(["--sub", "bridge", "--ns", ns, "--ttl", "300"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let p = std::env::temp_dir().join(format!("graphlink-bridge-token-{}-{}", std::process::id(), unique()));
    std::fs::write(&p, String::from_utf8_lossy(&o.stdout).trim()).unwrap();
    p
}

#[test]
fn the_bridge_puts_the_token_it_was_given_in_its_hello_to_the_seat() {
    let remote = serve();
    let secret = secret_file();
    let tf = token_file(&secret, "kitchen");
    let want = std::fs::read_to_string(&tf).unwrap();
    let mut seat = Seat::start_with(&remote, &["--token-file", tf.to_str().unwrap()]);
    assert!(seat.until(10000, opened), "{}", seat.stderr());
    // the seat sees, in the hello the bridge sent, the token (the bridge says the remote's namespace to the seat)
    let seen = seat.events.iter().find_map(|e| if let Event::Opened { peer_token, .. } = e { peer_token.clone() } else { None });
    assert_eq!(seen.as_deref(), Some(want.trim()));
}

#[test]
fn a_remote_that_wants_a_token_gets_the_bridges_remote_token_which_names_the_seats_namespace() {
    let secret = secret_file();
    let remote = serve_with(&["--secret-file", secret.to_str().unwrap()]);   // the remote checks every hello
    let mut without = Seat::start(&remote);
    assert!(without.until(10000, |s| s.ctl.is_closed() || s.events.iter().any(|e| matches!(e, Event::Closed { .. }))) || !without.until(1000, opened), "the bridge went on without a token");
    // the bridge says the SEAT's namespace to the remote, so the token names it
    let tf = token_file(&secret, "membrane");
    let mut seat = Seat::start_with(&remote, &["--remote-token-file", tf.to_str().unwrap()]);
    assert!(seat.until(10000, opened), "{}", seat.stderr());
    seat.send(vec![Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None }]);
    assert!(seat.until(10000, |s| s.cell(&key("kitchen::Lamp:desk", "power")).is_some()), "{}", seat.stderr());
}

#[test]
fn a_listening_bridge_with_a_secret_refuses_a_remote_without_a_token_and_goes_on_listening() {
    let secret = secret_file();
    let (mut seat, addr) = Seat::start_listening_with(&["--secret-file", secret.to_str().unwrap()]);
    let o = Command::new(cli_bin()).args(["write", &addr, "membrane::Lamp:1", "power", "\"on\""]).stdout(Stdio::piped()).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("refused: auth"), "{}", String::from_utf8_lossy(&o.stdout));
    assert!(!seat.ops().iter().any(|o| matches!(o, Op::Wr { .. })));
    // a token for another namespace than the hello's is refused the same way
    let wrong = token_file(&secret, "hall");
    let o = Command::new(cli_bin()).args(["write", &addr, "membrane::Lamp:1", "power", "\"on\"", "--ns", "garage", "--token-file", wrong.to_str().unwrap()]).stdout(Stdio::piped()).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("refused: auth"));
    // the seat's own namespace is never granted to a remote
    let mine = token_file(&secret, "membrane");
    let o = Command::new(cli_bin()).args(["write", &addr, "membrane::Lamp:1", "power", "\"on\"", "--ns", "membrane", "--token-file", mine.to_str().unwrap()]).stdout(Stdio::piped()).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("refused: auth"));
    // and the right one is served: the bridge was still listening
    let good = token_file(&secret, "garage");
    let out = Command::new(cli_bin()).args(["write", &addr, "membrane::Lamp:1", "power", "\"on\"", "--ns", "garage", "--token-file", good.to_str().unwrap()]).stdout(Stdio::piped()).spawn().unwrap();
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Wr { .. }))), "{}", seat.stderr());
    let wid = seat.ops().iter().find_map(|o| if let Op::Wr { wid, .. } = o { Some(wid.clone()) } else { None }).unwrap();
    seat.send(vec![Op::Res { wid, refused: None }]);
    assert_eq!(String::from_utf8_lossy(&out.wait_with_output().unwrap().stdout).trim(), "ok");
}

#[test]
fn a_bridge_open_beyond_loopback_must_check_tokens() {
    let o = Command::new(BRIDGE).args(["listen", "0.0.0.0:0", "--allow-remote", "--peer", "x", "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", "1", "--depth", "1"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--secret-file"), "{}", String::from_utf8_lossy(&o.stderr));
}

// ---- TLS ---------------------------------------------------------------------------------------------------------------------------------------

fn tls_dir(tag: &str) -> std::path::PathBuf { std::env::temp_dir().join(format!("graphlink-bridge-tls-{tag}-{}-{}", std::process::id(), unique())) }

#[test]
fn a_listening_bridge_makes_its_certificate_and_a_remote_that_trusts_it_reaches_the_seat() {
    let d = tls_dir("listen");
    let (mut seat, addr) = Seat::start_listening_with(&["--tls-dir", d.to_str().unwrap()]);
    assert!(d.join("cert.pem").is_file() && d.join("key.pem").is_file(), "the bridge makes its certificate before it says it listens");
    let cert = d.join("cert.pem");
    let out = Command::new(cli_bin()).args(["write", &addr, "membrane::Lamp:1", "power", "\"on\"", "--tls-cert", cert.to_str().unwrap()]).stdout(Stdio::piped()).spawn().unwrap();
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Wr { .. }))), "{}", seat.stderr());
    let wid = seat.ops().iter().find_map(|o| if let Op::Wr { wid, .. } = o { Some(wid.clone()) } else { None }).unwrap();
    seat.send(vec![Op::Res { wid, refused: None }]);
    assert_eq!(String::from_utf8_lossy(&out.wait_with_output().unwrap().stdout).trim(), "ok");
}

#[test]
fn a_remote_that_is_plain_or_trusts_another_certificate_never_reaches_the_seat() {
    let d = tls_dir("mine");
    let (seat, addr) = Seat::start_listening_with(&["--tls-dir", d.to_str().unwrap()]);
    let other = tls_dir("other");
    graphlink_net::tls::make_certs(&other, &["127.0.0.1".to_string(), "localhost".to_string()]).unwrap();
    let wrong = Command::new(cli_bin()).args(["write", &addr, "membrane::Lamp:1", "power", "\"on\"", "--tls-cert", other.join("cert.pem").to_str().unwrap()]).output().unwrap();
    assert!(!wrong.status.success(), "a certificate the client does not trust was accepted");
    let plain = Command::new(cli_bin()).args(["write", &addr, "membrane::Lamp:1", "power", "\"on\""]).output().unwrap();
    assert!(!plain.status.success(), "a plain client was served by a TLS bridge");
    assert!(!seat.ops().iter().any(|o| matches!(o, Op::Wr { .. })));
}

#[test]
fn a_connecting_bridge_checks_the_remotes_certificate() {
    let d = tls_dir("remote");
    let remote = serve_with(&["--tls-dir", d.to_str().unwrap()]);
    let cert = d.join("cert.pem");
    let mut seat = Seat::start_with(&remote, &["--tls-cert", cert.to_str().unwrap()]);
    assert!(seat.until(10000, opened), "{}", seat.stderr());
    seat.send(vec![Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None }]);
    assert!(seat.until(10000, |s| s.cell(&key("kitchen::Lamp:desk", "power")) == Some(json!("off"))), "{}", seat.stderr());
    // no certificate named: the bridge speaks plain to a TLS remote and gets nowhere
    let mut plain = Seat::start(&remote);
    assert!(!plain.until(2000, opened), "the bridge opened a plain link to a TLS remote");
}

// ---- the seat's own nodes have no namespace prefix: a bare id is the seat's ---------------------------------------------------------------------

#[test]
fn a_bare_id_is_the_seats_own_node_for_a_remotes_subscription() {
    let (mut seat, addr) = Seat::start_listening();
    let (_w, _lines) = watch(&addr, &["Lamp:desk"]);
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Sub { target: Target::Id(i), .. } if i == "Lamp:desk"))), "a subscription to a bare id never reached the seat: {}", seat.stderr());
}

#[test]
fn a_bare_id_is_the_seats_own_node_for_a_remotes_write() {
    let (mut seat, addr) = Seat::start_listening();
    let out = Command::new(cli_bin()).args(["write", &addr, "Lamp:desk", "power", "\"on\""]).stdout(Stdio::piped()).spawn().unwrap();
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Wr { id, .. } if id == "Lamp:desk"))), "a write to a bare id never reached the seat: {}", seat.stderr());
    let wid = seat.ops().iter().find_map(|o| if let Op::Wr { wid, .. } = o { Some(wid.clone()) } else { None }).unwrap();
    seat.send(vec![Op::Res { wid, refused: None }]);
    assert_eq!(String::from_utf8_lossy(&out.wait_with_output().unwrap().stdout).trim(), "ok");
}

// ---- a bridge a seat restarts ------------------------------------------------------------------------------------------------------------------

#[test]
fn a_bridge_started_again_clears_the_cell_table_its_dead_predecessor_left() {
    let remote = serve();
    let name = peer_name();
    let _names = Names(name.clone());
    let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 4096).unwrap();
    let _sc = Cells::create(format!("/gl-{name}-sc"), 16, 64, 256, 1).unwrap();
    // what a bridge killed with -9 leaves behind: its own region name
    std::mem::forget(Cells::create(format!("/gl-{name}-pc"), 8, 16, 16, 1).unwrap());
    let mut link = Link::new(Me { ns: "membrane".into(), build: "t".into(), epoch: 1.0, support: vec![VERSION], initiator: true });
    ctl.send(&link.open()).unwrap();
    let mut b = Kill(Command::new(BRIDGE).args(["connect", &remote.addr, "--peer", &name, "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", "1000", "--depth", "8"])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap());
    let end = Instant::now() + Duration::from_secs(10);
    let mut opened = false;
    while Instant::now() < end && !opened {
        while let Ok(Some(f)) = ctl.recv() { let (ev, reply) = link.receive(f); if ev.iter().any(|e| matches!(e, Event::Opened { .. })) { opened = true; } if let Some(r) = reply { ctl.send(&r).unwrap(); } }
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut err = String::new();
    if !opened { let _ = b.0.kill(); if let Some(e) = b.0.stderr.as_mut() { let _ = e.read_to_string(&mut err); } }
    assert!(opened, "the bridge could not start over a stale cell table: {err}");
}

#[test]
fn a_bridge_told_to_die_with_its_parent_ends_when_its_parent_is_gone() {
    let remote = serve();
    let name = peer_name();
    let _names = Names(name.clone());
    let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 4096).unwrap();
    let _sc = Cells::create(format!("/gl-{name}-sc"), 16, 64, 256, 1).unwrap();
    let mut link = Link::new(Me { ns: "membrane".into(), build: "t".into(), epoch: 1.0, support: vec![VERSION], initiator: true });
    ctl.send(&link.open()).unwrap();
    // a shell starts the bridge in the background, prints its pid, stays a moment and exits: the bridge is orphaned (it names the shell as its parent, as a supervising seat names itself)
    let cmd = format!("GRAPHLINK_PARENT=$$ {BRIDGE} connect {} --peer {name} --slots 64 --key-cap 128 --val-cap 1024 --epoch 1 --spins 1000 --depth 8 --die-with-parent >/dev/null 2>&1 </dev/null & echo $!; sleep 2", remote.addr);
    let mut shell = Command::new("sh").arg("-c").arg(cmd).stdout(Stdio::piped()).spawn().unwrap();
    let mut first = String::new();
    BufReader::new(shell.stdout.as_mut().unwrap()).read_line(&mut first).unwrap();
    let pid: i32 = first.trim().parse().expect("the shell printed the bridge's pid");
    // the bridge must have opened its link first: an orphan that never started proves nothing
    let end = Instant::now() + Duration::from_secs(10);
    let mut opened = false;
    while Instant::now() < end && !opened {
        while let Ok(Some(f)) = ctl.recv() { let (ev, reply) = link.receive(f); if ev.iter().any(|e| matches!(e, Event::Opened { .. })) { opened = true; } if let Some(r) = reply { ctl.send(&r).unwrap(); } }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(opened, "the bridge never opened its link");
    let _ = shell.wait();   // the parent is gone now
    let alive = |pid: i32| Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().map_or(false, |s| s.success());
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && alive(pid) { std::thread::sleep(Duration::from_millis(20)); }
    let still = alive(pid);
    if still { let _ = Command::new("kill").arg(pid.to_string()).status(); }
    assert!(!still, "the orphaned bridge is still running");
}

// ---- a seat's name on the wire: two seats are both `membrane`, so each bridge says what its seat is called across the link --------------------------

#[test]
fn with_a_seat_name_the_bridge_says_it_to_the_remote_and_the_remote_reads_the_seats_nodes_under_it() {
    let (mut seat, addr) = Seat::start_listening_with(&["--seat-name", "rosie"]);
    // a bare remote: it sees the seat's hello (the name, not `membrane`) and subscribes to a node under the name
    let mut tcp = graphlink_net::Tcp::connect(addr.as_str()).unwrap();
    let mut link = Link::new(Me { ns: "memo".into(), build: "t".into(), epoch: 1.0, support: vec![VERSION], initiator: true });
    tcp.send(&link.open()).unwrap();
    let mut events: Vec<Event> = vec![];
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !events.iter().any(|e| matches!(e, Event::Opened { .. })) {
        if let Ok(Some(f)) = tcp.recv() { let (ev, reply) = link.receive(f); events.extend(ev); if let Some(r) = reply { tcp.send(&r).unwrap(); } }
        std::thread::sleep(Duration::from_millis(5));
    }
    let said = events.iter().find_map(|e| if let Event::Opened { peer_ns, .. } = e { Some(peer_ns.clone()) } else { None });
    assert_eq!(said.as_deref(), Some("rosie"), "the bridge says the seat's name across the link");
    tcp.send(&link.send(vec![Op::Sub { target: Target::Id("rosie::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None }, Op::Sub { target: Target::Id("hall::Door:1".into()), props: None, limit: None }]).unwrap()).unwrap();
    // the seat is asked for its own (bare) id; the foreign one is not passed on
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Sub { target: Target::Id(i), .. } if i == "Lamp:desk"))), "the seat was never asked for its bare id: {:?}", seat.ops());
    assert!(!seat.ops().iter().any(|o| matches!(o, Op::Sub { target: Target::Id(i), .. } if i.contains("Door"))));
    // the seat answers with cells under its bare id; the remote gets the value under the name
    seat.sc.put("Lamp:desk\u{1}", 1.0, &json!(true)).unwrap();
    seat.sc.put("Lamp:desk\u{1}power", 1.0, &json!("off")).unwrap();
    let mut got: Option<Frame> = None;
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && got.is_none() {
        if let Ok(Some(f)) = tcp.recv() {
            let (ev, reply) = link.receive(f);
            if let Some(r) = reply { tcp.send(&r).unwrap(); }
            for e in ev { if let Event::Op(Op::Val { id, body: graphlink_core::frame::ValBody::Props(p), .. }) = e { if p["power"] == json!("off") { got = Some(Frame { v: 1, n: 0, ack: 0, ops: vec![Op::Val { id, r: 0.0, t: None, rid: None, body: graphlink_core::frame::ValBody::Props(p) }] }); } } }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let Some(Frame { ops, .. }) = got else { panic!("the remote never got the value: {}", seat.stderr()) };
    assert!(matches!(&ops[0], Op::Val { id, .. } if id == "rosie::Lamp:desk"), "{ops:?}");
}

#[test]
fn with_a_seat_name_a_remote_write_under_the_name_reaches_the_seat_as_a_bare_id() {
    let (mut seat, addr) = Seat::start_listening_with(&["--seat-name", "rosie"]);
    let out = Command::new(cli_bin()).args(["write", &addr, "rosie::Lamp:desk", "power", "\"on\""]).stdout(Stdio::piped()).spawn().unwrap();
    assert!(seat.until(10000, |s| s.ops().iter().any(|o| matches!(o, Op::Wr { id, .. } if id == "Lamp:desk"))), "{:?}", seat.ops());
    let wid = seat.ops().iter().find_map(|o| if let Op::Wr { wid, .. } = o { Some(wid.clone()) } else { None }).unwrap();
    seat.send(vec![Op::Res { wid, refused: None }]);
    assert_eq!(String::from_utf8_lossy(&out.wait_with_output().unwrap().stdout).trim(), "ok");
}

#[test]
fn with_a_seat_name_a_bare_id_from_the_remote_is_refused() {
    let (seat, addr) = Seat::start_listening_with(&["--seat-name", "rosie"]);
    // a bare id is not the seat's: the seat is `rosie` across the link
    let o = Command::new(cli_bin()).args(["write", &addr, "Lamp:desk", "power", "\"on\""]).stdout(Stdio::piped()).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("refused:"), "{}", String::from_utf8_lossy(&o.stdout));
    assert!(!seat.ops().iter().any(|o| matches!(o, Op::Wr { .. })));
}

// ---- reclaiming slots (docs/shared-memory.md, section 4b): the bridge acknowledges the seat's removals, and reuses its own Gone slots once the seat has acknowledged them

#[test]
fn the_bridge_says_which_removals_of_the_seats_table_it_has_seen() {
    let remote = serve();
    let mut seat = Seat::start(&remote);
    assert!(seat.until(10000, opened));
    for i in 0..3 { let k = key(&format!("membrane::Lamp:l{i}"), "power"); seat.sc.put(&k, 1.0, &json!("on")).unwrap(); seat.sc.mark(&k, 2.0, CellState::Gone, "").unwrap(); }
    let acked = |s: &mut Seat| s.pc.as_ref().map_or(false, |p| p.peer_ack(SPINS, DEPTH).unwrap_or(0) == 3);
    assert!(seat.until(10000, acked), "the seat removed three cells, the bridge should say it has seen them\n{}", seat.stderr());
}

#[test]
fn a_full_table_takes_the_cells_that_did_not_fit_once_the_seat_has_acknowledged_the_gone_ones() {
    let remote = serve();
    let mut seat = Seat::start_with(&remote, &["--slots", "4"]);
    assert!(seat.until(10000, opened));
    let gone = |s: &Seat, id: &str| s.pc.as_ref().and_then(|p| p.get(&key(id, ""), SPINS, DEPTH).ok().flatten()).map_or(false, |c| c.state == CellState::Gone);
    // four nodes the remote does not have fill the four slots with Gone cells
    for i in 0..4 { seat.send(vec![Op::Read { id: format!("kitchen::Lamp:n{i}"), props: vec![], rid: format!("r{i}") }]); }
    assert!(seat.until(10000, |s| (0..4).all(|i| gone(s, &format!("kitchen::Lamp:n{i}")))), "{}", seat.stderr());
    // a fifth does not fit: no cell for it (and the bridge keeps it to try again)
    seat.send(vec![Op::Read { id: "kitchen::Lamp:n4".into(), props: vec![], rid: "r4".into() }]);
    assert!(!seat.until(1500, |s| gone(s, "kitchen::Lamp:n4")), "the table is full and nothing was acknowledged");
    // the seat has read the four removals: it says so in its own table
    let g = seat.pc.as_ref().unwrap().gone_seq();
    assert_eq!(g, 4);
    seat.sc.ack_seen(g).unwrap();
    assert!(seat.until(10000, |s| gone(s, "kitchen::Lamp:n4")), "after the acknowledgement the fifth takes a freed slot\n{}", seat.stderr());
}

// ---- routing: the bridge says `seek` and a router fronts the namespace (protocol 3) ----------------------------------------------------------

/// A stand-in for a router: it fronts `ns`, records the `seek` the bridge's hello carried, and serves one node. (The real router is
/// exercised in `graphlink-router`; here the point is that the bridge asks it to front `ns` instead of dialing the owner directly.)
fn fake_front(ns: &str, node: (&str, &str, J)) -> (String, std::sync::Arc<std::sync::Mutex<Option<Seek>>>) {
    let l = graphlink_net::Listener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen2 = seen.clone();
    let (ns, id, prop) = (ns.to_string(), node.0.to_string(), node.1.to_string());
    let value = node.2;
    std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(10);
        let mut tcp = loop {
            if let Some(t) = l.accept().unwrap() { break t; }
            if Instant::now() > end { return; }
            std::thread::sleep(Duration::from_millis(5));
        };
        let mut link = Link::new(Me { ns: ns.clone(), build: "front".into(), epoch: 1.0, support: vec![VERSION, V3], initiator: false });
        // the bridge speaks first: take its hello (the seek), then answer as the namespace it fronts
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            match tcp.recv() {
                Ok(Some(f)) => {
                    let (evs, _) = link.receive(f);
                    if let Some(Event::Opened { peer_seek, .. }) = evs.iter().find(|e| matches!(e, Event::Opened { .. })) { *seen2.lock().unwrap() = peer_seek.clone(); }
                    if evs.iter().any(|e| matches!(e, Event::Opened { .. })) { let h = link.open(); let _ = tcp.send(&h); break; }
                }
                Ok(None) => {}
                Err(_) => return,
            }
            if Instant::now() > end { return; }
            std::thread::sleep(Duration::from_millis(5));
        }
        loop {
            match tcp.recv() {
                Ok(Some(f)) => {
                    let (evs, reply) = link.receive(f);
                    if let Some(r) = reply { let _ = tcp.send(&r); }
                    let mut out = vec![];
                    for e in evs { if let Event::Op(Op::Sub { target: Target::Id(i), .. }) = e { if i == id { let mut m = serde_json::Map::new(); m.insert(prop.clone(), value.clone()); out.push(Op::Val { id: id.clone(), r: 1.0, t: None, rid: None, body: graphlink_core::frame::ValBody::Props(J::Object(m)) }); } } }
                    if !out.is_empty() { if let Ok(f) = link.send(out) { let _ = tcp.send(&f); } }
                }
                Ok(None) => { if tcp.is_closed() { return; } }
                Err(_) => return,
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    (addr, seen)
}

#[test]
fn a_bridge_told_to_seek_reaches_its_namespace_through_a_router() {
    let (addr, seen) = fake_front("kitchen", ("kitchen::Lamp:desk", "power", json!("off")));
    let mut seat = Seat::start_at(&addr, &["--seek", "kitchen", "--seek-ttl", "8"]);
    assert!(seat.until(10000, opened), "the bridge never opened toward the seat: {}", seat.stderr());
    // the bridge's hello toward the front carried seek=kitchen (the router fronts it, the bridge learns it as the remote ns)
    assert_eq!(seen.lock().unwrap().as_ref().map(|s| s.ns.clone()), Some("kitchen".to_string()));
    let ns = seat.events.iter().find_map(|e| if let Event::Opened { peer_ns, .. } = e { Some(peer_ns.clone()) } else { None });
    assert_eq!(ns.as_deref(), Some("kitchen"), "the seat sees the namespace the router fronts");
    seat.send(vec![Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None }]);
    assert!(seat.until(10000, |s| s.cell(&key("kitchen::Lamp:desk", "power")) == Some(json!("off"))), "no value through the router: {}", seat.stderr());
}

#[test]
fn seek_and_seek_ttl_go_together() {
    let o = Command::new(BRIDGE).args(["connect", "127.0.0.1:1", "--peer", "x", "--seek", "kitchen", "--slots", "64", "--key-cap", "128", "--val-cap", "1024", "--epoch", "1", "--spins", "1", "--depth", "1"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--seek-ttl"), "{}", String::from_utf8_lossy(&o.stderr));
}
