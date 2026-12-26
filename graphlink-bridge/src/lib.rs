//! graphlink-bridge: TCP outward, shared memory inward, in protocol v2 (docs/events-v2.md): a relay of events. It joins a seat to a remote peer so that the seat needs no socket: to the seat the bridge is an ordinary
//! local peer (the control rings a seat makes for a declared peer), and what the bridge says about itself is the remote's own namespace.
//!
//!   graphlink-bridge connect <addr> --peer <name> --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>
//!   (`--die-with-parent`: end when the process that started the bridge is gone (the process named by the environment variable GRAPHLINK_PARENT, else the one that started it), so a seat that supervises its bridge never leaves one behind)
//!   (optional: --token-file <f> the token the seat minted for this peer, put in the hello to the seat; --remote-token-file <f> the token the remote asks for, put in the hello to the remote;
//!    --secret-file <f> check every remote hello: its token must verify and name the remote's namespace; required with --allow-remote)
//!   (--seek <ns> --seek-ttl <n>: `connect` only: <addr> is a ROUTER, not the owner. The bridge's hello asks it to front the namespace `ns` (protocol 3 `seek`); the router forwards to the owner,
//!    directly or through another router. The bridge then learns that namespace as the remote's and shows it to the seat as always, so the seat and the graph never see the router)
//!   (TLS: `listen --tls-dir <dir> [--tls-san <name>]...` speaks TLS with a self-signed certificate made in <dir> at the first run (its names: the address, `localhost` when it is loopback, and the --tls-san ones);
//!    `connect --tls-cert <file> [--tls-name <name>]` trusts exactly that certificate and checks it covers the name dialled)
//!   graphlink-bridge listen  <addr> --peer <name> ... the same ... [--allow-remote]   wait for the remote to connect (a loopback address unless --allow-remote)
//!   graphlink-bridge own     <addr> --peer <name> --ns <ns> --ring <bytes> ... the same numbers ... [--allow-remote]   the other way round: no seat. The bridge makes the control rings
//!   (`/gl-<name>-ctl`) as a seat would, so a shared-memory peer attaches; it listens as `listen` does and to the remote it is the peer's namespace `--ns`. `own` serves one remote after another: a remote that
//!   goes does not end the bridge or the peer's link (`listen` and `connect` end with their remote).
//!
//! There is no table. The bridge keeps a replica of what each end exports (the `val`s, `end`s and `chunk`s it sends) and is the owner of what it sends the other end: one `val` per entity that changed with its
//! current props, a round closed by `end`, under the owner's numbers (`--queue-bytes`, `--window`, `--stall-s`, `--reassembly-bytes`: no defaults) and the frame limit of the rings. What an end asks (`wr`, `res`,
//! `page`) is passed on. A node outside the remote's namespace is dropped both ways. When either end goes, the bridge says `bye` to the other and ends. `run()` is the whole program (it reads the process's
//! arguments and exits the process): the `graphlink-bridge` binary calls it, and so can a host that wants to ship the bridge as its own binary.
use std::collections::BTreeMap;
use std::process::exit;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use graphlink_auth::check_hello;
use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::{Frame, Op, Seek, V2, V3};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{Change, ReaderLimits, Replica};
use graphlink_core::transport::Transport;
use graphlink_net::{Listener, Tcp};
use graphlink_shm::v2::V2Params;
use graphlink_shm::Shm;
use serde_json::{Map, Value as J};
const OPTIONS: [&str; 1] = ["--peer"];

fn usage(msg: &str) -> ! {
    eprintln!("{msg}\nusage:\n  graphlink-bridge connect|listen|own <addr> --peer <name> --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n> [--allow-remote (listen, own)] [--ns <ns> --ring <bytes> (own)]");
    exit(2)
}

struct Config { v2: V2Params, tls_dir: Option<String>, tls_cert: Option<String>, tls_name: Option<String>, sans: Vec<String>, token_file: Option<String>, remote_token_file: Option<String>, secret_file: Option<String>, seek: Option<(String, u32)>, listen: bool, ns: Option<String>, ring: Option<usize>, addr: String, peer: String }

fn parse(args: &[String]) -> Config {
    let own = args.first().map(String::as_str) == Some("own");
    let listen = match args.first().map(String::as_str) { Some("connect") => false, Some("listen") | Some("own") => true, _ => usage("the command is `connect`, `listen` or `own`") };
    let addr = args.get(1).filter(|a| !a.starts_with("--")).unwrap_or_else(|| usage("connect and listen need an address")).clone();
    let mut allow_remote = false;
    let mut sans: Vec<String> = vec![];
    let mut optional: BTreeMap<&str, String> = BTreeMap::new();
    let mut given: BTreeMap<&str, String> = BTreeMap::new();
    let mut i = 2;
    while i < args.len() {
        if listen && args[i] == "--allow-remote" { allow_remote = true; i += 1; continue; }
        if args[i] == "--die-with-parent" { // the supervising process names itself in GRAPHLINK_PARENT (no race with its own death right after it starts the bridge); otherwise the parent now
            let parent = std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id);
            PARENT.store(parent, std::sync::atomic::Ordering::Relaxed); i += 1; continue; }
        if args[i] == "--tls-san" { sans.push(args.get(i + 1).unwrap_or_else(|| usage("--tls-san needs a value")).clone()); i += 2; continue; }
        if let Some(o) = ["--token-file", "--remote-token-file", "--secret-file", "--tls-dir", "--tls-cert", "--tls-name", "--seek", "--seek-ttl", "--ns", "--ring", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes"].iter().find(|o| **o == args[i]) {
            optional.insert(o, args.get(i + 1).unwrap_or_else(|| usage(&format!("{o} needs a value"))).clone());
            i += 2;
            continue;
        }
        let Some(opt) = OPTIONS.iter().find(|o| **o == args[i]) else { usage(&format!("unknown option {}", args[i])) };
        given.insert(opt, args.get(i + 1).unwrap_or_else(|| usage(&format!("{opt} needs a value"))).clone());
        i += 2;
    }
    let missing: Vec<&str> = OPTIONS.iter().copied().filter(|o| !given.contains_key(o)).collect();
    if !missing.is_empty() { usage(&format!("missing: {} (the numbers are the owner's: there are no defaults)", missing.join(", "))); }
    let v2 = match V2Params::parse(&|o| optional.get(o).cloned()) { Ok(Some(p)) => p, Ok(None) => usage("missing: --queue-bytes, --window, --stall-s, --reassembly-bytes (the numbers of protocol v2 are the owner's: there are no defaults)"), Err(e) => usage(&e) };
    if listen && !allow_remote {
        use std::net::ToSocketAddrs;
        let loopback = addr.to_socket_addrs().map(|mut a| a.all(|x| x.ip().is_loopback())).unwrap_or(false);
        if !loopback { usage(&format!("{addr} is not a loopback address: a bridge listens on one only with --allow-remote")); }
    }
    if allow_remote && !optional.contains_key("--secret-file") { usage("--allow-remote needs --secret-file: a bridge open beyond loopback must check every remote's token"); }
    if listen && (optional.contains_key("--tls-cert") || optional.contains_key("--tls-name")) { usage("--tls-cert and --tls-name are for `connect`; a listening bridge has --tls-dir"); }
    if !listen && (optional.contains_key("--tls-dir") || !sans.is_empty()) { usage("--tls-dir and --tls-san are for `listen`; a connecting bridge has --tls-cert"); }
    // `--seek <ns>`: the link reaches the remote namespace THROUGH A ROUTER (protocol 3): the router fronts `ns` and forwards. It needs the ttl (the number of hops it may take).
    let seek = match (optional.get("--seek"), optional.get("--seek-ttl")) {
        (None, None) => None,
        (Some(ns), Some(ttl)) => {
            let ttl: u32 = ttl.parse().unwrap_or_else(|_| usage(&format!("--seek-ttl is a positive integer, not {ttl}")));
            if ttl == 0 { usage("--seek-ttl must be at least 1"); }
            Some((ns.clone(), ttl))
        }
        _ => usage("--seek and --seek-ttl go together"),
    };
    if listen && seek.is_some() { usage("--seek is for `connect`: a listening bridge waits for the remote to dial it"); }
    // `own`: the bridge makes the rings a seat would make, so a shared-memory peer on a machine with no seat attaches to them; the peer's namespace and the ring size are the owner's numbers
    if own {
        let missing: Vec<&str> = ["--ns", "--ring"].into_iter().filter(|o| !optional.contains_key(o)).collect();
        if !missing.is_empty() { usage(&format!("missing: {} (the numbers are the owner's: there are no defaults)", missing.join(", "))); }
        if let Some(o) = ["--seek", "--token-file", "--remote-token-file", "--tls-cert", "--tls-name"].into_iter().find(|o| optional.contains_key(o)) { usage(&format!("{o} is not for `own`: the bridge is the seat to the peer and the peer's namespace to the remote")); }
    } else if let Some(o) = ["--ns", "--ring"].into_iter().find(|o| optional.contains_key(o)) { usage(&format!("{o} is for `own`")); }
    let ring: Option<usize> = optional.get("--ring").map(|r| r.parse().unwrap_or_else(|_| usage(&format!("--ring is a number of bytes, not {r}"))));
    Config { v2, tls_dir: optional.get("--tls-dir").cloned(), tls_cert: optional.get("--tls-cert").cloned(), tls_name: optional.get("--tls-name").cloned(), sans, token_file: optional.get("--token-file").cloned(), remote_token_file: optional.get("--remote-token-file").cloned(), secret_file: optional.get("--secret-file").cloned(), seek, listen, ns: optional.get("--ns").cloned(), ring, addr, peer: given["--peer"].clone() }
}
fn fail(msg: &str) -> ! { eprintln!("graphlink-bridge: {msg}"); exit(1) }

fn me_with(ns: &str, initiator: bool, support: Vec<u32>) -> Me {
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    Me { ns: ns.into(), build: format!("graphlink-bridge {}", env!("CARGO_PKG_VERSION")), epoch, support, initiator }
}


/// the process that started the bridge, when it was told to die with it (`--die-with-parent`); 0 = not told
static PARENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// a pause between polls; a bridge told to die with its parent ends here, once the parent is gone (a process whose parent ends is handed to another: its parent id changes)
fn nap() {
    let want = PARENT.load(std::sync::atomic::Ordering::Relaxed);
    if want != 0 && std::os::unix::process::parent_id() != want { exit(0); }
    std::thread::sleep(Duration::from_millis(5));
}


/// what the rings side is called across the link
struct Wire { name: String }

/// what one end exports, as the owner toward the other end sees it: the replica's entities of one namespace
struct View<'a> { r: &'a Replica, prefix: &'a str }
impl State for View<'_> {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> {
        if !eid.starts_with(self.prefix) { return None; }
        self.r.get(eid).map(|e| (e.r, e.props.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))
    }
    fn is_exported(&self, eid: &str) -> bool { eid.starts_with(self.prefix) && self.r.get(eid).is_some() }
    fn exported_ids(&self) -> Vec<String> { self.r.ids_under(self.prefix).into_iter().map(str::to_string).collect() }
}

fn changed_id(c: &Change) -> &str { match c { Change::Value { eid, .. } | Change::Gone { eid } | Change::Refused { eid, .. } => eid } }

fn limits(p: V2Params, frame_limit: usize) -> OwnerLimits { OwnerLimits { queue_bytes: p.queue_bytes, window: p.window, stall_s: p.stall_s, frame_limit } }

/// the rings side of the bridge: what the peer (or the seat) exports and what the remote exports, kept across the remotes of an `own` bridge
struct Relay {
    /// the namespace of the remote this peer is served with
    ns: String,
    link: Link,
    /// what the peer exports
    from_peer: Replica,
    /// what the remote exports
    from_remote: Replica,
    /// the owner toward the peer: what the remote exports
    to_peer: Owner,
    round: u64,
    joined: bool,
}

/// how a served remote ended
enum Ended { /// the remote went and the peer's link is still open: `own` serves the next one
    RemoteGone, /// the peer went, or the bridge ends with its remote
    Done }

impl Relay {
    fn open(ctl: &mut Shm, seat_hello: Option<Frame>, remote_ns: &str, own: bool, token: Option<&String>, p: V2Params, t0: Instant) -> (Relay, bool) {
        let mut link = Link::new(me_with(remote_ns, own, vec![V2]));
        if let Some(t) = token { link = link.with_token(t.clone()); }
        let _ = ctl.send(&link.open());
        let (events, reply) = match seat_hello { Some(h) => link.receive(h), None => (vec![], None) };
        if let Some(r) = reply { let _ = ctl.send(&r); }
        let done = events.iter().any(|e| matches!(e, Event::Failed { .. } | Event::Closed { .. }));
        let relay = Relay { ns: remote_ns.to_string(), link, from_peer: Replica::new(ReaderLimits { reassembly_bytes: p.reassembly_bytes }), from_remote: Replica::new(ReaderLimits { reassembly_bytes: p.reassembly_bytes }),
            to_peer: Owner::new(limits(p, ctl.frame_limit()), V2, t0.elapsed().as_secs_f64()), round: 1, joined: false };
        (relay, done)
    }

    /// serve one remote until it or the peer goes
    #[allow(clippy::too_many_arguments)]
    fn serve(&mut self, ctl: &mut Shm, tcp: &mut Tcp, remote: &mut Link, early: Vec<Event>, peer_ns: &str, own: bool, p: V2Params, t0: Instant) -> Ended {
        let (peer_prefix, remote_prefix) = (format!("{peer_ns}::"), format!("{}::", self.ns));
        let mut to_remote_owner = Owner::new(limits(p, ctl.frame_limit()), V2, t0.elapsed().as_secs_f64());
        to_remote_owner.join(&View { r: &self.from_peer, prefix: &peer_prefix });   // the remote's first round: everything the peer exports now
        let mut round = 1u64;
        let (mut to_remote, mut to_peer): (Vec<Op>, Vec<Op>) = (vec![], vec![]);
        let mut done = self.from_remote_events(early, peer_ns, &mut to_peer, &mut to_remote, &mut to_remote_owner);
        while !done {
            // what the peer says
            while let Ok(Some(f)) = ctl.recv() {
                let (events, reply) = self.link.receive(f);
                if let Some(r) = reply { let _ = ctl.send(&r); }
                for ev in events {
                    match ev {
                        Event::Op(op @ (Op::Val { .. } | Op::End { .. } | Op::Chunk { .. })) => { for c in self.from_peer.apply(&op) { to_remote_owner.changed(changed_id(&c)); } }
                        Event::Op(Op::Resync { have }) => self.to_peer.resync(&have, &View { r: &self.from_remote, prefix: &remote_prefix }),
                        Event::Op(Op::Wr { wid, id, prop, value }) => {
                            if id.starts_with(&remote_prefix) { to_remote.push(Op::Wr { wid, id, prop, value }); }
                            else { to_peer.push(Op::Res { wid, refused: Some(format!("not a node of {}: {id}", self.ns)) }); }
                        }
                        Event::Op(Op::WrBatch { wid, writes }) => {
                            if writes.iter().all(|(id, _, _)| id.starts_with(&remote_prefix)) { to_remote.push(Op::WrBatch { wid, writes }); }
                            else { to_peer.push(Op::Res { wid, refused: Some(format!("not a node of {}", self.ns)) }); }
                        }
                        Event::Op(op @ (Op::Res { .. } | Op::Read { .. } | Op::Query { .. })) => to_remote.push(op),
                        Event::Failed { .. } | Event::Closed { .. } => done = true,
                        _ => {}
                    }
                }
            }
            if ctl.is_closed() { done = true; }
            // what the remote says
            while let Ok(Some(f)) = tcp.recv() {
                let (events, reply) = remote.receive(f);
                if let Some(r) = reply { let _ = tcp.send(&r); }
                if self.from_remote_events(events, peer_ns, &mut to_peer, &mut to_remote, &mut to_remote_owner) { done = true; }
            }
            if tcp.is_closed() { done = true; }
            let now = t0.elapsed().as_secs_f64();
            // the rounds: what changed since the last turn is sent as one group to each end, under its bounds
            if self.link.is_open() {
                if !self.joined { self.to_peer.join(&View { r: &self.from_remote, prefix: &remote_prefix }); self.joined = true; }
                self.to_peer.commit(self.round); self.round += 1;
                for f in self.to_peer.pump(&View { r: &self.from_remote, prefix: &remote_prefix }, &mut self.link, ctl.pending_bytes(), now) { let _ = ctl.send(&f); }
                if self.link.ack_due() { if let Ok(f) = self.link.ack_frame() { let _ = ctl.send(&f); } }
                if let Some(bye) = self.to_peer.check_stall(&mut self.link, now) { let _ = ctl.send(&bye); eprintln!("graphlink-bridge: the peer did not acknowledge frames for too long: overloaded"); done = true; }
            }
            to_remote_owner.commit(round); round += 1;
            for f in to_remote_owner.pump(&View { r: &self.from_peer, prefix: &peer_prefix }, remote, tcp.pending_bytes(), now) { let _ = tcp.send(&f); }
            if remote.ack_due() { if let Ok(f) = remote.ack_frame() { let _ = tcp.send(&f); } }
            if let Some(bye) = to_remote_owner.check_stall(remote, now) { let _ = tcp.send(&bye); eprintln!("graphlink-bridge: the remote did not acknowledge frames for too long: overloaded"); done = true; }
            if !to_remote.is_empty() { if let Ok(f) = remote.send(std::mem::take(&mut to_remote)) { let _ = tcp.send(&f); } }
            // what the remote asked waits for the peer's link to open: with `own` a remote can write before the peer has answered the hello, and the write must not be lost
            if !to_peer.is_empty() && self.link.is_open() { if let Ok(f) = self.link.send(std::mem::take(&mut to_peer)) { let _ = ctl.send(&f); } }
            if !done { nap(); }
        }
        // either end went: tell the other and end. With `own` the peer is not told when the REMOTE went: its link stays open for the next remote, and what the remote exported goes `gone` to it
        if let Ok(f) = remote.send(vec![Op::Bye { why: "the seat went".into() }]) { let _ = tcp.send(&f); }
        if own && !ctl.is_closed() && self.link.is_open() {
            for id in self.from_remote.ids_under("").into_iter().map(str::to_string).collect::<Vec<_>>() { self.to_peer.changed(&id); }
            self.from_remote = Replica::new(ReaderLimits { reassembly_bytes: p.reassembly_bytes });
            // the peer is told at once, not when the next remote comes (what the queue bound holds back goes with the next remote's turns)
            self.to_peer.commit(self.round); self.round += 1;
            for f in self.to_peer.pump(&View { r: &self.from_remote, prefix: &remote_prefix }, &mut self.link, ctl.pending_bytes(), t0.elapsed().as_secs_f64()) { let _ = ctl.send(&f); }
            ctl.flush();
            return Ended::RemoteGone;
        }
        if let Ok(f) = self.link.send(vec![Op::Bye { why: "the remote went".into() }]) { let _ = ctl.send(&f); }
        ctl.flush();
        Ended::Done
    }

    /// what the remote said: its exports into the replica, its writes and receipts to the peer, its pages (the rows of its namespace only); true when its link ended
    fn from_remote_events(&mut self, events: Vec<Event>, peer_ns: &str, to_peer: &mut Vec<Op>, to_remote: &mut Vec<Op>, to_remote_owner: &mut Owner) -> bool {
        let (peer_prefix, remote_prefix) = (format!("{peer_ns}::"), format!("{}::", self.ns));
        let mut end = false;
        for ev in events {
            match ev {
                Event::Op(op @ (Op::Val { .. } | Op::End { .. } | Op::Chunk { .. })) => { for c in self.from_remote.apply(&op) { self.to_peer.changed(changed_id(&c)); } }
                Event::Op(Op::Resync { have }) => to_remote_owner.resync(&have, &View { r: &self.from_peer, prefix: &peer_prefix }),
                Event::Op(Op::Wr { wid, id, prop, value }) => {
                    if id.starts_with(&peer_prefix) || !id.contains("::") { to_peer.push(Op::Wr { wid, id, prop, value }); }
                    else { to_remote.push(Op::Res { wid, refused: Some(format!("not a node of {peer_ns}: {id}")) }); }
                }
                Event::Op(Op::WrBatch { wid, writes }) => {
                    if writes.iter().all(|(id, _, _)| id.starts_with(&peer_prefix) || !id.contains("::")) { to_peer.push(Op::WrBatch { wid, writes }); }
                    else { to_remote.push(Op::Res { wid, refused: Some(format!("not a node of {peer_ns}")) }); }
                }
                Event::Op(Op::Res { wid, refused }) => to_peer.push(Op::Res { wid, refused }),
                Event::Op(Op::Page { qid, rows, next, total }) => {
                    let rows = rows.into_iter().filter(|r| r.get("id").and_then(J::as_str).map_or(false, |id| id.starts_with(&remote_prefix))).collect();
                    to_peer.push(Op::Page { qid, rows, next, total });
                }
                Event::Failed { .. } | Event::Closed { .. } => end = true,
                _ => {}
            }
        }
        end
    }
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = parse(&args);
    let t0 = Instant::now();

    // the rings first. A seat made them and has already sent its hello; with `own` there is no seat: the bridge makes the rings (a peer attaches to them as it would to a seat's) and the hello waits for the
    // remote's namespace. `peer_ns` is what the rings side is called across the link: the seat's namespace, or with `own` the peer's.
    let (mut ctl, seat_hello, peer_ns) = match &cfg.ns {
        None => {
            let mut ctl = Shm::attach(format!("/gl-{}-ctl", cfg.peer)).unwrap_or_else(|e| fail(&format!("cannot attach the seat's control rings: {e}")));
            let seat_hello: Frame = loop {
                match ctl.recv() { Ok(Some(f)) => break f, Ok(None) => { if ctl.is_closed() { exit(0); } nap(); } Err(e) => fail(&format!("the seat's rings: {e}")) }
            };
            let seat_ns = seat_hello.ops.iter().find_map(|o| if let Op::Hello { ns, .. } = o { Some(ns.clone()) } else { None }).unwrap_or_else(|| fail("the seat's first frame is not a hello"));
            (ctl, Some(seat_hello), seat_ns)
        }
        Some(ns) => {
            // what a bridge that was killed left under this name is removed first
            graphlink_shm::remove_region(&format!("/gl-{}-ctl", cfg.peer)).unwrap_or_else(|e| fail(&format!("cannot clear the old control rings: {e}")));
            let ctl = Shm::create(format!("/gl-{}-ctl", cfg.peer), cfg.ring.unwrap_or_else(|| fail("own needs --ring"))).unwrap_or_else(|e| fail(&format!("cannot make the control rings: {e}")));
            (ctl, None, ns.clone())
        }
    };
    let own = cfg.ns.is_some();
    let wire = Wire { name: peer_ns.clone() };
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("cannot read {path}: {e}"))).trim().to_string();
    let secret: Option<Vec<u8>> = cfg.secret_file.as_deref().map(|p| read(p).into_bytes());
    let remote_token: Option<String> = cfg.remote_token_file.as_deref().map(read);
    let seat_token: Option<String> = cfg.token_file.as_deref().map(read);

    // toward the remote. `listen`: serve the first remote whose hello is good (one that fails its check is told `refused: auth` and dropped, and the bridge listens on); `connect`: dial once.
    let listener = if cfg.listen {
        let mut l = Listener::bind(cfg.addr.as_str()).unwrap_or_else(|e| fail(&format!("cannot listen on {}: {e}", cfg.addr)));
        if let Some(dir) = &cfg.tls_dir {
            // TLS: the certificate is made here at the first run (the names: the address, `localhost` for a loopback one, and --tls-san), before the bridge says it listens, so a client can read it
            let dir = std::path::Path::new(dir);
            graphlink_net::tls::make_certs(dir, &graphlink_net::tls::sans_for(l.local_addr().unwrap().ip(), &cfg.sans)).unwrap_or_else(|e| fail(&e));
            l = l.with_tls(graphlink_net::tls::TlsServer::from_files(&dir.join("cert.pem"), &dir.join("key.pem")).unwrap_or_else(|e| fail(&e)));
        }
        println!("listening {}", l.local_addr().unwrap());
        use std::io::Write;
        std::io::stdout().flush().ok();
        Some(l)
    } else { None };
    // `own` serves one remote after another: the rings side (its link and what each end exports) is kept when a remote goes and used by the next one
    let mut relay: Option<Relay> = None;
    let mut seat_hello = seat_hello;
    let mut accept_err = String::new();   // the last failed accept that was written
    loop {
    let (mut tcp, mut remote, remote_ns, early) = loop {
        let mut tcp = match &listener {
            Some(l) => loop {
                match l.accept() { Ok(Some(t)) => break t, Ok(None) => { if ctl.is_closed() { exit(0); } nap(); }
                    // a client that reset before it was accepted fails here on macOS (`Invalid argument`): that client is lost, the bridge is not
                    Err(e) => { if e.to_string() != accept_err { accept_err = e.to_string(); eprintln!("graphlink-bridge: accept: {e}"); } if ctl.is_closed() { exit(0); } nap(); } }
            },
            None => match &cfg.tls_cert {
                None => Tcp::connect(cfg.addr.as_str()),
                Some(cert) => {
                    let client = graphlink_net::tls::TlsClient::trusting(std::path::Path::new(cert)).unwrap_or_else(|e| fail(&e));
                    Tcp::connect_tls(cfg.addr.as_str(), cfg.tls_name.as_deref().unwrap_or(graphlink_net::tls::host_of(&cfg.addr)), &client)
                }
            }.unwrap_or_else(|e| fail(&format!("cannot connect to {}: {e}", cfg.addr))),
        };
        // say the seat's namespace (and the token the owner gave for the remote), learn the remote's. With `--seek` the remote is a router: the hello asks it to front `ns`.
        let mut link = match &cfg.seek {
            Some((ns, ttl)) => Link::new(me_with(&wire.name, !cfg.listen, vec![V2, V3])).with_seek(Seek { ns: ns.clone(), ttl: *ttl, path: vec![] }),
            None => Link::new(me_with(&wire.name, !cfg.listen, vec![V2])),
        };
        if let Some(t) = &remote_token { link = link.with_token(t.clone()); }
        let _ = tcp.send(&link.open());
        let mut early: Vec<Event> = vec![];
        let verdict: Result<String, String> = loop {
            match tcp.recv() {
                Ok(Some(f)) => {
                    let (events, reply) = link.receive(f);
                    if let Some(r) = reply { let _ = tcp.send(&r); }
                    if let Some(Event::Failed { why }) = events.iter().find(|e| matches!(e, Event::Failed { .. })) { break Err(format!("the remote refused: {why}")); }
                    let opened = events.iter().find_map(|e| if let Event::Opened { peer_ns, peer_token, .. } = e { Some((peer_ns.clone(), peer_token.clone())) } else { None });
                    early.extend(events.into_iter().filter(|e| matches!(e, Event::Op(_) | Event::Closed { .. })));
                    if let Some((ns, token)) = opened {
                        // with a secret the remote's hello must carry a token that verifies and names the hello's namespace (the seat's own is never granted)
                        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                        match secret.as_deref().map(|s| check_hello(token.as_deref(), &ns, &[wire.name.as_str()], s, now)) {
                            Some(Err(why)) => { if let Ok(f) = link.send(vec![Op::Bye { why: "refused: auth".into() }]) { let _ = tcp.send(&f); } break Err(format!("hello of {ns:?} refused: {why}")); }
                            _ => break Ok(ns),
                        }
                    }
                }
                Ok(None) => { if tcp.is_closed() || ctl.is_closed() { if ctl.is_closed() { exit(0); } break Err("the remote went before its hello".into()); } nap(); }
                Err(e) => break Err(e),
            }
        };
        match verdict {
            Ok(ns) if relay.as_ref().map_or(false, |k| k.ns != ns) => { eprintln!("graphlink-bridge: a remote of {ns:?} is dropped: this peer serves {:?}", relay.as_ref().unwrap().ns); }
            Ok(ns) => break (tcp, link, ns, early),
            Err(why) if cfg.listen => { eprintln!("graphlink-bridge: {why}"); }
            Err(why) => fail(&why),
        }
    };

    // toward the rings side: the hello in the remote's name (the answer to the seat's, or with `own` the seat's own: the peer answers it)
    let mut rl = match relay.take() {
        Some(r) => r,
        None => { let (r, failed) = Relay::open(&mut ctl, seat_hello.take(), &remote_ns, own, seat_token.as_ref(), cfg.v2, t0); if failed { eprintln!("graphlink-bridge: the rings side ended at its hello"); exit(0); } r }
    };
    match rl.serve(&mut ctl, &mut tcp, &mut remote, early, &wire.name, own, cfg.v2, t0) {
        Ended::RemoteGone => { relay = Some(rl); }
        Ended::Done => break,
    }
    }
}
