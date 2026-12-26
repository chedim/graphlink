//! What the bridge tests share: the remote (a v2 owner and replica over TCP), the seat or peer end (the rings and `graphlink_shm::v2::Side`), and the bridge as a child process.
#![allow(dead_code)]
use std::collections::BTreeMap;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::{Op, V2};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{ReaderLimits, Replica};
use graphlink_core::transport::Transport;
use graphlink_net::{Listener, Tcp};
use graphlink_shm::v2::{Side, V2Params};
use graphlink_shm::Shm;
use serde_json::{json, Map, Value as J};

pub const BRIDGE: &str = env!("CARGO_BIN_EXE_graphlink-bridge");
pub const PARAMS: V2Params = V2Params { queue_bytes: 1 << 20, window: 64, stall_s: 60.0, reassembly_bytes: 1 << 20 };
/// the four numbers of v2 as the bridge's command line takes them
pub const NUMBERS: [&str; 8] = ["--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"];

pub struct Kill(pub Child);
impl Drop for Kill { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }
pub fn unique() -> u64 { static N: AtomicU64 = AtomicU64::new(0); N.fetch_add(1, Ordering::SeqCst) }
/// a peer name short enough for a region name
pub fn peer_name() -> String { format!("r{}x{}", std::process::id() % 100000, unique()) }
pub struct Names(pub String);
impl Drop for Names { fn drop(&mut self) { let _ = graphlink_shm::remove_region(&format!("/gl-{}-ctl", self.0)); } }

pub fn cli_bin() -> std::path::PathBuf { let mut p = std::path::PathBuf::from(BRIDGE); p.set_file_name("graphlink"); p }
pub fn secret_file() -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("graphlink-bridge-secret-{}-{}", std::process::id(), unique()));
    std::fs::write(&p, format!("{:0>64x}", (std::process::id() as u64) << 20 | unique())).unwrap();
    p
}
pub fn token_file(secret: &std::path::Path, ns: &str) -> std::path::PathBuf {
    let o = Command::new(cli_bin()).args(["token", "mint", "--secret-file"]).arg(secret).args(["--sub", "bridge", "--ns", ns, "--ttl", "300"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let p = std::env::temp_dir().join(format!("graphlink-bridge-token-{}-{}", std::process::id(), unique()));
    std::fs::write(&p, String::from_utf8_lossy(&o.stdout).trim()).unwrap();
    p
}

/// what the remote owns
#[derive(Default)]
pub struct World(pub BTreeMap<String, (f64, Map<String, J>)>);
impl State for World {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> { self.0.get(eid).cloned() }
    fn is_exported(&self, eid: &str) -> bool { self.0.contains_key(eid) }
    fn exported_ids(&self) -> Vec<String> { self.0.keys().cloned().collect() }
}

/// the remote end of a bridge: a v2 owner and replica over one TCP connection
pub struct Remote {
    pub tcp: Tcp, pub link: Link, pub owner: Owner, pub world: World, pub replica: Replica, pub round: u64, pub rev: f64, pub t0: Instant,
    /// the ops the bridge sent that are not exports (writes, receipts, pages)
    pub ops: Vec<Op>, pub events: Vec<Event>,
}
impl Remote {
    fn with(tcp: Tcp, ns: &str, support: Vec<u32>, initiator: bool) -> Remote {
        let mut tcp = tcp;
        let mut link = Link::new(Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support, initiator });
        tcp.send(&link.open()).unwrap();   // both ends say their hello on meeting
        let owner = Owner::new(OwnerLimits { queue_bytes: 1 << 20, window: 64, stall_s: 60.0, frame_limit: 60000 }, V2, 0.0);
        Remote { tcp, link, owner, world: World::default(), replica: Replica::new(ReaderLimits { reassembly_bytes: 1 << 20 }), round: 1, rev: 0.0, t0: Instant::now(), ops: vec![], events: vec![] }
    }
    /// dial a listening bridge as a remote of namespace `ns`
    pub fn dial(addr: &str, ns: &str) -> Remote { Remote::with(Tcp::connect(addr).unwrap(), ns, vec![V2], true) }
    /// the same, with the token the bridge's secret asks for
    pub fn dial_with_token(addr: &str, ns: &str, token: &str) -> Remote {
        let mut tcp = Tcp::connect(addr).unwrap();
        let mut link = Link::new(Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support: vec![V2], initiator: true }).with_token(token.to_string());
        tcp.send(&link.open()).unwrap();
        let owner = Owner::new(OwnerLimits { queue_bytes: 1 << 20, window: 64, stall_s: 60.0, frame_limit: 60000 }, V2, 0.0);
        Remote { tcp, link, owner, world: World::default(), replica: Replica::new(ReaderLimits { reassembly_bytes: 1 << 20 }), round: 1, rev: 0.0, t0: Instant::now(), ops: vec![], events: vec![] }
    }
    /// a remote a connecting bridge dials: listen on a loopback port and accept the bridge when it comes
    pub fn listen() -> (Listener, String) { let l = Listener::bind("127.0.0.1:0").unwrap(); let a = l.local_addr().unwrap().to_string(); (l, a) }
    pub fn from_tcp(tcp: Tcp, ns: &str, initiator: bool) -> Remote { Remote::with(tcp, ns, vec![V2], initiator) }
    pub fn accept(l: &Listener, ns: &str) -> Remote { Remote::accept_with(l, ns, vec![V2]) }
    pub fn accept_with(l: &Listener, ns: &str, support: Vec<u32>) -> Remote {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(t) = l.accept().unwrap() { return Remote::with(t, ns, support, false); }
            assert!(Instant::now() < end, "the bridge never dialled");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    pub fn step(&mut self) {
        while let Ok(Some(f)) = self.tcp.recv() {
            let (events, reply) = self.link.receive(f);
            if let Some(r) = reply { self.tcp.send(&r).unwrap(); }
            for e in events {
                match &e {
                    Event::Opened { .. } => self.owner.join(&self.world),
                    Event::Op(op @ (Op::Val { .. } | Op::End { .. } | Op::Chunk { .. })) => { self.replica.apply(op); }
                    Event::Op(op) => self.ops.push(op.clone()),
                    _ => {}
                }
                self.events.push(e);
            }
        }
        if self.link.is_open() {
            self.owner.commit(self.round); self.round += 1;
            let now = self.t0.elapsed().as_secs_f64();
            for f in self.owner.pump(&self.world, &mut self.link, self.tcp.pending_bytes(), now) { let _ = self.tcp.send(&f); }
            if self.link.ack_due() { if let Ok(f) = self.link.ack_frame() { let _ = self.tcp.send(&f); } }
        }
    }
    pub fn send(&mut self, ops: Vec<Op>) { let f = self.link.send(ops).expect("link open"); self.tcp.send(&f).unwrap(); }
    pub fn set(&mut self, eid: &str, prop: &str, v: J) {
        self.rev += 1.0;
        let rev = self.rev;
        let e = self.world.0.entry(eid.to_string()).or_insert((0.0, Map::new()));
        e.0 = rev; e.1.insert(prop.into(), v);
        self.owner.changed(eid);
    }
    pub fn retire(&mut self, eid: &str) { self.world.0.remove(eid); self.owner.changed(eid); }
    pub fn prop(&self, eid: &str, prop: &str) -> Option<J> { self.replica.get(eid).and_then(|e| e.props.get(prop).cloned()) }
    pub fn is_open(&self) -> bool { self.link.is_open() }
    pub fn said_bye(&self) -> bool { self.events.iter().any(|e| matches!(e, Event::Closed { .. } | Event::Failed { .. })) || self.tcp.is_closed() }
}

/// the seat's (or the peer's) end of the rings, as a v2 peer plays it
pub struct Seat {
    pub _names: Names, pub name: String, pub ctl: Shm, pub link: Link, pub side: Side, pub events: Vec<Event>, pub ops: Vec<Op>, pub t0: Instant,
}
impl Seat {
    /// the seat makes the rings, says hello as the initiator of namespace `ns`
    pub fn make(ns: &str) -> Seat {
        let name = peer_name();
        let names = Names(name.clone());
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
        let mut link = Link::new(Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support: vec![V2], initiator: true });
        ctl.send(&link.open()).unwrap();
        let side = Side::new(PARAMS, ctl.frame_limit(), V2, 0.0);
        Seat { _names: names, name, ctl, link, side, events: vec![], ops: vec![], t0: Instant::now() }
    }
    /// a peer attaches to the rings an `own` bridge made, and says hello as the answerer
    pub fn attach(name: &str, ns: &str) -> Seat {
        let names = Names(name.to_string());
        let mut ctl = Shm::attach(format!("/gl-{name}-ctl")).expect("the bridge made no control rings");
        let mut link = Link::new(Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support: vec![V2], initiator: false });
        ctl.send(&link.open()).unwrap();
        let side = Side::new(PARAMS, ctl.frame_limit(), V2, 0.0);
        Seat { _names: names, name: name.to_string(), ctl, link, side, events: vec![], ops: vec![], t0: Instant::now() }
    }
    pub fn step(&mut self) {
        while let Ok(Some(f)) = self.ctl.recv() {
            let (events, reply) = self.link.receive(f);
            if let Some(r) = reply { self.ctl.send(&r).unwrap(); }
            for e in events {
                if let Event::Op(op) = &e { self.side.on_op(op); if !matches!(op, Op::Val { .. } | Op::End { .. } | Op::Chunk { .. }) { self.ops.push(op.clone()); } }
                self.events.push(e);
            }
        }
        if self.link.is_open() { let _ = self.side.drive_now(&mut self.ctl, &mut self.link, true); }
    }
    pub fn send(&mut self, ops: Vec<Op>) { let f = self.link.send(ops).expect("link open"); self.ctl.send(&f).unwrap(); }
    pub fn opened(&self) -> bool { self.events.iter().any(|e| matches!(e, Event::Opened { .. })) }
    pub fn ended(&self) -> bool { self.ctl.is_closed() || self.events.iter().any(|e| matches!(e, Event::Closed { .. } | Event::Failed { .. })) }
}

pub fn until(what: &str, ms: u64, mut step: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end { if step() { return; } std::thread::sleep(Duration::from_millis(1)); }
    panic!("{what}");
}

/// a bridge as a child process, its standard error in a file
pub fn bridge(args: &[&str]) -> (Kill, std::path::PathBuf) {
    let log = std::env::temp_dir().join(format!("graphlink-bridge-log-{}-{}", std::process::id(), unique()));
    let child = Command::new(BRIDGE).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(std::fs::File::create(&log).unwrap()).spawn().unwrap();
    (Kill(child), log)
}
pub fn listening(k: &mut Kill) -> String {
    use std::io::{BufRead, BufReader};
    let mut line = String::new();
    BufReader::new(k.0.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    line.trim().strip_prefix("listening ").unwrap_or_else(|| panic!("the first line was {line:?}")).to_string()
}
pub fn stderr(log: &std::path::Path) -> String { std::fs::read_to_string(log).unwrap_or_default() }
pub fn j(s: &str) -> J { json!(s) }
