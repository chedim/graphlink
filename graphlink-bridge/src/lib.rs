//! graphlink-bridge: TCP outward, shared memory inward. It joins a seat to a remote peer so that the seat needs no socket: to the seat the bridge is an ordinary local peer (the control rings and
//! cell table a seat makes for a declared peer), and what the bridge says about itself is the remote's own namespace.
//!
//!   graphlink-bridge connect <addr> --peer <name> --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n>
//!   (`--die-with-parent`: end when the process that started the bridge is gone (the process named by the environment variable GRAPHLINK_PARENT, else the one that started it), so a seat that supervises its bridge never leaves one behind)
//!   (`--seat-name <name>`: what the seat is called across the link, for two seats that are both `membrane`: said in the hello to the remote, put before the seat's ids going out and required on the ids coming in)
//!   (optional: --token-file <f> the token the seat minted for this peer, put in the hello to the seat; --remote-token-file <f> the token the remote asks for, put in the hello to the remote;
//!    --secret-file <f> check every remote hello: its token must verify and name the remote's namespace; required with --allow-remote)
//!   (--seek <ns> --seek-ttl <n>: `connect` only: <addr> is a ROUTER, not the owner. The bridge's hello asks it to front the namespace `ns` (protocol 3 `seek`); the router forwards to the owner,
//!    directly or through another router. The bridge then learns that namespace as the remote's and shows it to the seat as always, so the seat and the graph never see the router)
//!   (TLS: `listen --tls-dir <dir> [--tls-san <name>]...` speaks TLS with a self-signed certificate made in <dir> at the first run (its names: the address, `localhost` when it is loopback, and the --tls-san ones);
//!    `connect --tls-cert <file> [--tls-name <name>]` trusts exactly that certificate and checks it covers the name dialled)
//!   graphlink-bridge listen  <addr> --peer <name> ... the same ... [--allow-remote]   wait for the remote to connect (a loopback address unless --allow-remote)
//!   graphlink-bridge own     <addr> --peer <name> --ns <ns> --ring <bytes> ... the same numbers ... [--allow-remote]   the other way round: no seat. The bridge makes the rings and the seat's cell table
//!   (`/gl-<name>-ctl`, `/gl-<name>-sc`) as a seat would, so an unmodified shared-memory peer attaches and makes `/gl-<name>-pc`; it listens as `listen` does and to the remote it is the peer's namespace `--ns`.
//!   The remote's `sub`, `read`, `query` and `wr` of the peer's nodes are answered from the peer's cells and the rings; the peer's reads of the seat's nodes go to the remote and its values become cells in `-sc`.
//!   `own` serves one remote after another: a remote that goes does not end the bridge or the peer's link (`listen` and `connect` end with their remote).
//!
//! The seat makes `/gl-<name>-ctl` (control rings) and `/gl-<name>-sc` (its own cell table) first; the bridge attaches the rings, connects to `<addr>`, learns the remote's namespace from its
//! `hello`, makes `/gl-<name>-pc` (the bridge's cell table: the remote's values, as the seat reads them) and answers the seat's `hello` with that namespace. Toward the remote the bridge says the
//! seat's namespace. What the seat asks (`sub`, `unsub`, `read`, `query`, `wr`) goes to the remote; what the remote answers goes back: values become cells, receipts and pages go over the rings.
//! A node outside the remote's namespace is dropped both ways. The other way round, a remote's `sub` of a node of the seat's namespace goes to the seat over the rings, the seat answers it by writing
//! its own cell table, and the bridge reads those cells and sends the remote a `val` for each new one (`gone` for a node that is gone); a remote's `wr` goes to the seat and the seat's receipt back.
//! The cell table's slot count, key and value capacities, epoch, and the reader's spin and depth limits are the owner's numbers: no defaults. After `listen` says `listening <addr>` the first remote
//! to connect is the one the bridge serves.
//! When either end goes, the bridge says `bye` to the other and ends. `run()` is the whole program (it reads the process's arguments and exits the process): the `graphlink-bridge` binary calls it, and so can
//! a host that wants to ship the bridge as its own binary.
use std::collections::{BTreeMap, BTreeSet};
use std::process::exit;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use graphlink_auth::check_hello;
use graphlink_core::frame::{Frame, Op, Seek, Target, ValBody, VERSION, V3};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_net::{Listener, Tcp};
use graphlink_shm::cells::{Cells, CellsReader, CellState, Reclaim};
use graphlink_shm::Shm;
use serde_json::{json, Value as J};

const OPTIONS: [&str; 7] = ["--peer", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth"];

fn usage(msg: &str) -> ! {
    eprintln!("{msg}\nusage:\n  graphlink-bridge connect|listen|own <addr> --peer <name> --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> [--allow-remote (listen, own)] [--ns <ns> --ring <bytes> (own)]");
    exit(2)
}

struct Config { seat_name: Option<String>, tls_dir: Option<String>, tls_cert: Option<String>, tls_name: Option<String>, sans: Vec<String>, token_file: Option<String>, remote_token_file: Option<String>, secret_file: Option<String>, seek: Option<(String, u32)>, listen: bool, ns: Option<String>, ring: Option<usize>, addr: String, peer: String, slots: u64, key_cap: u32, val_cap: u32, epoch: u64, spins: u64, depth: usize }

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
        if let Some(o) = ["--token-file", "--remote-token-file", "--secret-file", "--tls-dir", "--tls-cert", "--tls-name", "--seat-name", "--seek", "--seek-ttl", "--ns", "--ring"].iter().find(|o| **o == args[i]) {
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
    fn num<T: std::str::FromStr>(g: &BTreeMap<&str, String>, o: &str) -> T { g[o].parse().unwrap_or_else(|_| usage(&format!("{o} is not a number: {}", g[o]))) }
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
        if let Some(o) = ["--seat-name", "--seek", "--token-file", "--remote-token-file", "--tls-cert", "--tls-name"].into_iter().find(|o| optional.contains_key(o)) { usage(&format!("{o} is not for `own`: the bridge is the seat to the peer and the peer's namespace to the remote")); }
    } else if let Some(o) = ["--ns", "--ring"].into_iter().find(|o| optional.contains_key(o)) { usage(&format!("{o} is for `own`")); }
    let ring: Option<usize> = optional.get("--ring").map(|r| r.parse().unwrap_or_else(|_| usage(&format!("--ring is a number of bytes, not {r}"))));
    Config { seat_name: optional.get("--seat-name").cloned(), tls_dir: optional.get("--tls-dir").cloned(), tls_cert: optional.get("--tls-cert").cloned(), tls_name: optional.get("--tls-name").cloned(), sans, token_file: optional.get("--token-file").cloned(), remote_token_file: optional.get("--remote-token-file").cloned(), secret_file: optional.get("--secret-file").cloned(), seek, listen, ns: optional.get("--ns").cloned(), ring, addr, peer: given["--peer"].clone(), slots: num(&given, "--slots"), key_cap: num(&given, "--key-cap"), val_cap: num(&given, "--val-cap"), epoch: num(&given, "--epoch"), spins: num(&given, "--spins"), depth: num(&given, "--depth") }
}

fn fail(msg: &str) -> ! { eprintln!("graphlink-bridge: {msg}"); exit(1) }

fn me_with(ns: &str, initiator: bool, support: Vec<u32>) -> Me {
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    Me { ns: ns.into(), build: format!("graphlink-bridge {}", env!("CARGO_PKG_VERSION")), epoch, support, initiator }
}

fn me(ns: &str, initiator: bool) -> Me { me_with(ns, initiator, vec![VERSION]) }

/// the process that started the bridge, when it was told to die with it (`--die-with-parent`); 0 = not told
static PARENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// a pause between polls; a bridge told to die with its parent ends here, once the parent is gone (a process whose parent ends is handed to another: its parent id changes)
fn nap() {
    let want = PARENT.load(std::sync::atomic::Ordering::Relaxed);
    if want != 0 && std::os::unix::process::parent_id() != want { exit(0); }
    std::thread::sleep(Duration::from_millis(5));
}

/// the remote's cell table as the seat reads it: one cell per prop and one for the node (`<id>` U+0001 `<prop>`, the node's own with an empty prop)
struct Published { cells: Cells, last: BTreeMap<String, (f64, J, CellState)>, pending: BTreeMap<String, (f64, J, CellState)>, told: BTreeSet<String> }

impl Published {
    fn put(&mut self, key: String, rev: f64, state: CellState, value: J) {
        let (old, same) = match self.last.get(&key) { Some((r, v, s)) => (*r, *s == state && *v == value), None => (0.0, false) };
        if same { return; }
        let rev = if rev > old { rev } else { old + 1.0 };   // a revision only grows
        let wrote = match state {
            CellState::Live => self.cells.put(&key, rev, &value),
            CellState::Gone => self.cells.mark(&key, rev, CellState::Gone, ""),
            CellState::Refused => self.cells.mark(&key, rev, CellState::Refused, value.as_str().unwrap_or("")),
        };
        if let Err(why) = wrote {
            // a value that does not fit its slot becomes a cell that says so, never an old value left in place
            if self.cells.mark(&key, rev, CellState::Refused, &why).is_err() {
                // not even that fits (the table is full): keep the cell to try again once the seat has acknowledged removals and slots are freed
                if self.told.insert(key.clone()) { eprintln!("graphlink-bridge: cannot publish {key:?} yet: {why}"); }   // once for the key, not at each retry
                self.pending.insert(key, (rev, value, state));
                return;
            }
        }
        self.pending.remove(&key);
        self.told.remove(&key);
        self.last.insert(key, (rev, value, state));
    }

    /// The remote that made these cells is gone: every cell it made becomes `Gone` (a seat that died did not retire its nodes), so the slots come back once the peer has acknowledged. What never got a slot is dropped.
    fn retire_all(&mut self) {
        self.pending = BTreeMap::new();
        self.told = BTreeSet::new();
        let live: Vec<String> = self.last.iter().filter(|(_, (_, _, st))| *st == CellState::Live).map(|(k, _)| k.clone()).collect();
        for k in live { self.put(k, 0.0, CellState::Gone, J::Null); }
        self.pending = BTreeMap::new();
    }

    /// Try again the cells that did not fit.
    fn retry(&mut self) {
        for (key, (rev, value, state)) in std::mem::take(&mut self.pending) { self.put(key, rev, state, value); }
    }

    fn val(&mut self, id: &str, r: f64, body: ValBody) {
        let ekey = format!("{id}\u{1}");
        match body {
            ValBody::Props(J::Object(props)) => {
                self.put(ekey, r, CellState::Live, json!(true));
                for (k, v) in props { self.put(format!("{id}\u{1}{k}"), r, CellState::Live, v); }
            }
            ValBody::Props(_) => {}
            ValBody::Gone => {
                // the node's cells all go: a prop cell left `Live` keeps its slot for the life of the table (docs/shared-memory.md 4b); what never got a slot is simply dropped
                self.pending.retain(|k, _| !k.starts_with(&ekey));
                self.told.retain(|k| !k.starts_with(&ekey));
                let props: Vec<String> = self.last.iter().filter(|(k, (_, _, st))| k.starts_with(&ekey) && **k != ekey && *st == CellState::Live).map(|(k, _)| k.clone()).collect();
                for k in props { self.put(k, r, CellState::Gone, J::Null); }
                self.put(ekey, r, CellState::Gone, J::Null);
            }
            ValBody::Refused(why) => self.put(ekey, r, CellState::Refused, json!(why)),
        }
    }
}

/// The seat's name on the wire. Without `--seat-name` it is the namespace the seat said in its hello and the seat's own ids go over as they are (bare, or under that namespace). With it, the seat is
/// called `name` across the link (two seats are both `membrane`: each bridge says what its seat is called): an id of the seat goes out as `<name>::<id>` and only an id under `<name>::` is taken
/// from the remote (the prefix is taken off); a bare id from the remote is not the seat's.
struct Wire { name: String, named: bool }

impl Wire {
    /// an id as the remote says it -> the seat's own id, or `None` when it is not a node of the seat
    fn inward(&self, id: &str) -> Option<String> {
        if self.named { id.strip_prefix(&format!("{}::", self.name)).map(str::to_string) }
        else if id.split_once("::").map_or(true, |(n, _)| n == self.name) { Some(id.to_string()) } else { None }
    }
    fn inward_target(&self, t: &Target) -> Option<Target> {
        match t {
            Target::Id(i) => self.inward(i).map(Target::Id),
            Target::Prefix(p) if !self.named => Some(Target::Prefix(p.clone())),
            Target::Prefix(p) => {
                let me = format!("{}::", self.name);
                if let Some(rest) = p.strip_prefix(&me) { Some(Target::Prefix(rest.to_string())) }
                else if me.starts_with(p.as_str()) { Some(Target::Prefix(String::new())) }   // a prefix of the name covers all of the seat
                else { None }
            }
        }
    }
    /// a node of the seat -> its id on the wire
    fn outward(&self, id: &str) -> String { if self.named { format!("{}::{id}", self.name) } else { id.to_string() } }
}

/// what the remote said: a value of a node of its namespace becomes cells; a receipt and a page (its rows of its namespace only) go to the seat; the end of the link ends the bridge
fn from_remote(events: Vec<Event>, remote_ns: &str, wire: &Wire, table: &mut Published, subs: &mut Subs, to_seat: &mut Vec<Op>, to_remote: &mut Vec<Op>) -> bool {
    let mine = |id: &str| id.split_once("::").map_or(false, |(n, _)| n == remote_ns);
    let mut end = false;
    for ev in events {
        match ev {
            // the remote reads the seat: only nodes of the seat go to the seat
            Event::Op(Op::Sub { target, props, limit }) => {
                let Some(target) = wire.inward_target(&target) else { continue };
                subs.add(target.clone(), props.clone());
                to_seat.push(Op::Sub { target, props, limit });
            }
            Event::Op(Op::Unsub { target }) => {
                let Some(target) = wire.inward_target(&target) else { continue };
                subs.remove(&target);
                to_seat.push(Op::Unsub { target });
            }
            Event::Op(Op::Wr { wid, id, prop, value }) => match wire.inward(&id) {
                Some(id) => to_seat.push(Op::Wr { wid, id, prop, value }),
                None => to_remote.push(Op::Res { wid, refused: Some(format!("not a node of {}: {id}", wire.name)) }),
            },
            Event::Op(Op::Val { id, r, body, .. }) => { if mine(&id) { table.val(&id, r, body); } }
            Event::Op(Op::Res { wid, refused }) => to_seat.push(Op::Res { wid, refused }),
            Event::Op(Op::Page { qid, rows, next, total }) => {
                let rows = rows.into_iter().filter(|r| r.get("id").and_then(J::as_str).map_or(false, mine)).collect();
                to_seat.push(Op::Page { qid, rows, next, total });
            }
            Event::Failed { .. } | Event::Closed { .. } => end = true,
            _ => {}
        }
    }
    end
}

/// what the remote subscribed to, and which cell revisions of the seat's table it has been sent
#[derive(Default)]
struct Subs { list: Vec<(Target, Option<Vec<String>>)>, sent: BTreeMap<String, f64>, down: BTreeSet<String>, stamp: Option<u64> }

fn covers(t: &Target, id: &str) -> bool { match t { Target::Id(i) => i == id, Target::Prefix(p) => id.starts_with(p.as_str()) } }

impl Subs {
    fn add(&mut self, target: Target, props: Option<Vec<String>>) {
        self.stamp = None;      // a new subscription reads the table whatever its stamp says
        self.forget(&target);   // a subscription again sends the values again
        self.list.retain(|(t, _)| *t != target);
        self.list.push((target, props));
    }
    fn remove(&mut self, target: &Target) { self.stamp = None; self.list.retain(|(t, _)| t != target); self.forget(target); }
    fn forget(&mut self, target: &Target) {
        self.sent.retain(|k, _| !covers(target, k.split('\u{1}').next().unwrap_or("")));
        self.down.retain(|id| !covers(target, id));
    }

    /// the seat's cells for what the remote subscribed to: a `val` for each node with a cell newer than the last one sent, `gone` (or `refused`) once for a node that is not live.
    /// The table is read only when something was written since the last pass (its stamp changed: reading the stamp copies no cell), and then ONCE, the cells grouped by node: the
    /// bridge polls every few milliseconds, and a pass over the whole table for every node of every poll kept a bridge at two thirds of a core with nothing happening
    fn relay(&mut self, reader: &CellsReader, spins: u64, depth: usize, wire: &Wire, out: &mut Vec<Op>) {
        if self.list.is_empty() { return; }
        let stamp = reader.generation();
        if self.stamp == Some(stamp) { return; }
        let mut by_id: BTreeMap<String, Vec<(String, graphlink_shm::cells::Cell)>> = BTreeMap::new();
        match reader.scan("", spins, depth) {
            Ok(rows) => for (k, c) in rows { if let Some((id, _)) = k.split_once('\u{1}') { by_id.entry(id.to_string()).or_default().push((k, c)); } },
            Err(e) => { eprintln!("graphlink-bridge: the seat's cells: {e}"); return }   // not stamped: the next poll reads again
        }
        let mut ids: BTreeSet<String> = BTreeSet::new();
        for (t, _) in &self.list {
            match t {
                Target::Id(i) => { ids.insert(i.clone()); }
                Target::Prefix(p) => { ids.extend(by_id.iter().filter(|(_, rows)| rows.iter().any(|(k, _)| k.starts_with(p.as_str()))).map(|(id, _)| id.clone())); }
            }
        }
        for id in ids {
            match reader.get(&format!("{id}\u{1}"), spins, depth) {
                Ok(Some(c)) if c.state != CellState::Live => {
                    if self.down.insert(id.clone()) {
                        let body = if c.state == CellState::Gone { ValBody::Gone } else { ValBody::Refused(c.value.as_str().unwrap_or("refused").to_string()) };
                        out.push(Op::Val { id: wire.outward(&id), r: c.rev, t: None, rid: None, body });
                    }
                    continue;
                }
                Ok(Some(_)) => { if self.down.remove(&id) { self.sent.retain(|k, _| !k.starts_with(&format!("{id}\u{1}"))); } }
                Ok(None) => continue,
                Err(e) => { eprintln!("graphlink-bridge: cell of {id}: {e}"); continue; }
            }
            let named: Vec<&Option<Vec<String>>> = self.list.iter().filter(|(t, _)| covers(t, &id)).map(|(_, p)| p).collect();
            let all = named.iter().any(|p| p.is_none());
            let wanted: Vec<&String> = named.iter().filter_map(|p| p.as_ref()).flatten().collect();
            let rows = by_id.remove(&id).unwrap_or_default();
            let (mut props, mut rev) = (serde_json::Map::new(), 0f64);
            for (key, c) in rows {
                let Some((_, prop)) = key.split_once('\u{1}').map(|(i, p)| (i.to_string(), p.to_string())) else { continue };
                if prop.is_empty() || c.state != CellState::Live || !(all || wanted.iter().any(|w| w.as_str() == prop)) { continue; }
                if self.sent.get(&key).map_or(true, |r| c.rev > *r) { self.sent.insert(key, c.rev); rev = rev.max(c.rev); props.insert(prop.to_string(), c.value); }
            }
            if !props.is_empty() { out.push(Op::Val { id: wire.outward(&id), r: rev, t: None, rid: None, body: ValBody::Props(J::Object(props)) }); }
        }
        self.stamp = Some(stamp);   // the stamp read BEFORE the pass: a write during it changes the stamp and is read by the next poll
    }
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = parse(&args);

    // the rings first. A seat made them and has already sent its hello; with `own` there is no seat: the bridge makes the rings and the seat's cell table (a peer attaches to them as it would to a
    // seat's) and the hello waits for the remote's namespace. `wire` is what the rings side is called across the link: the seat's namespace, or with `own` the peer's.
    let (mut ctl, seat_hello, wire, seat_table) = match &cfg.ns {
        None => {
            let mut ctl = Shm::attach(format!("/gl-{}-ctl", cfg.peer)).unwrap_or_else(|e| fail(&format!("cannot attach the seat's control rings: {e}")));
            let seat_hello: Frame = loop {
                match ctl.recv() { Ok(Some(f)) => break f, Ok(None) => { if ctl.is_closed() { exit(0); } nap(); } Err(e) => fail(&format!("the seat's rings: {e}")) }
            };
            let seat_ns = seat_hello.ops.iter().find_map(|o| if let Op::Hello { ns, .. } = o { Some(ns.clone()) } else { None }).unwrap_or_else(|| fail("the seat's first frame is not a hello"));
            // what the seat is called across the link
            (ctl, Some(seat_hello), Wire { name: cfg.seat_name.clone().unwrap_or_else(|| seat_ns.clone()), named: cfg.seat_name.is_some() }, None)
        }
        Some(ns) => {
            // what a bridge that was killed left under these names is removed first (the peer makes `-pc` itself)
            for part in ["ctl", "sc", "pc"] { graphlink_shm::remove_region(&format!("/gl-{}-{part}", cfg.peer)).unwrap_or_else(|e| fail(&format!("cannot clear the old {part} region: {e}"))); }
            let ctl = Shm::create(format!("/gl-{}-ctl", cfg.peer), cfg.ring.unwrap_or_else(|| fail("own needs --ring"))).unwrap_or_else(|e| fail(&format!("cannot make the control rings: {e}")));
            let sc = Cells::create(format!("/gl-{}-sc", cfg.peer), cfg.slots, cfg.key_cap, cfg.val_cap, cfg.epoch).unwrap_or_else(|e| fail(&format!("cannot make the seat's cell table: {e}")));
            (ctl, None, Wire { name: ns.clone(), named: false }, Some(sc))
        }
    };
    let own = seat_table.is_some();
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
    // `own` serves one remote after another: what belongs to the peer's side (its link, the cell table, the reader) is kept when a remote goes and used by the next one
    let mut kept: Option<(Link, Published, Option<CellsReader>, String, Vec<Op>)> = None;
    let mut seat_hello = seat_hello;
    let mut seat_table = seat_table;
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
            Some((ns, ttl)) => Link::new(me_with(&wire.name, !cfg.listen, vec![VERSION, V3])).with_seek(Seek { ns: ns.clone(), ttl: *ttl, path: vec![] }),
            None => Link::new(me(&wire.name, !cfg.listen)),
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
            Ok(ns) if kept.as_ref().map_or(false, |k| k.3 != ns) => { eprintln!("graphlink-bridge: a remote of {ns:?} is dropped: this peer serves {:?}", kept.as_ref().unwrap().3); }
            Ok(ns) => break (tcp, link, ns, early),
            Err(why) if cfg.listen => { eprintln!("graphlink-bridge: {why}"); }
            Err(why) => fail(&why),
        }
    };

    // toward the rings side: the remote's table, then the hello in the remote's name (the answer to the seat's, or with `own` the seat's own: the peer answers it)
    // the table and the reader are the two cell tables of the peer's rings: a bridge toward a seat makes `-pc` (the remote's values) and reads `-sc` (the seat's); with `own` it is the other way round
    // (`-sc` made above, and `-pc` is the peer's: it is attached once the peer has made it)
    let (made, read) = if own { ("sc", "pc") } else { ("pc", "sc") };
    let again = kept.take();
    let cells = match (seat_table.take(), &again) {
        (_, Some(_)) => None,
        (Some(sc), None) => Some(sc),
        (None, None) => {
            // this name is the bridge's own: what a bridge that was killed left under it is removed first
            graphlink_shm::remove_region(&format!("/gl-{}-{made}", cfg.peer)).unwrap_or_else(|e| fail(&format!("cannot clear the old cell table: {e}")));
            Some(Cells::create(format!("/gl-{}-{made}", cfg.peer), cfg.slots, cfg.key_cap, cfg.val_cap, cfg.epoch).unwrap_or_else(|e| fail(&format!("cannot make the cell table: {e}"))))
        }
    };
    let (mut seat, mut table, mut reader, events, peer_subs) = match again {
        // the next remote of an `own` bridge: the peer's link is open, the table and the reader are as they were; the remote asks for what it wants again
        // and what the peer subscribed to (once, to a seat that is now a new connection) is asked of this remote again
        Some((seat, mut table, reader, _, peer_subs)) => { table.last = BTreeMap::new(); table.pending = BTreeMap::new(); table.told = BTreeSet::new(); (seat, table, reader, vec![], peer_subs) }
        None => {
            let table = Published { cells: cells.unwrap(), last: BTreeMap::new(), pending: BTreeMap::new(), told: BTreeSet::new() };
            let reader: Option<CellsReader> = if own { None } else { Some(CellsReader::attach(format!("/gl-{}-{read}", cfg.peer)).unwrap_or_else(|e| fail(&format!("cannot attach the seat's cell table: {e}")))) };
            let mut seat = Link::new(me(&remote_ns, own));
            if let Some(t) = &seat_token { seat = seat.with_token(t.clone()); }
            let _ = ctl.send(&seat.open());
            let (events, reply) = match seat_hello.take() { Some(h) => seat.receive(h), None => (vec![], None) };
            if let Some(r) = reply { let _ = ctl.send(&r); }
            (seat, table, reader, events, vec![])
        }
    };
    let (events, mut peer_subs) = (events, peer_subs);
    let (mut reclaim, mut ack_failed) = (Reclaim::new(), false);
    let mut subs = Subs::default();
    let mut to_remote: Vec<Op> = peer_subs.clone();
    let mut to_seat: Vec<Op> = vec![];
    let mut done = events.iter().any(|e| matches!(e, Event::Failed { .. } | Event::Closed { .. }));
    if from_remote(early, &remote_ns, &wire, &mut table, &mut subs, &mut to_seat, &mut to_remote) { done = true; }

    while !done {
        // what the seat asks
        while let Ok(Some(f)) = ctl.recv() {
            let (events, reply) = seat.receive(f);
            if let Some(r) = reply { let _ = ctl.send(&r); }
            for ev in events {
                match ev {
                    Event::Op(Op::Wr { wid, id, prop, value }) => {
                        if id.split_once("::").map_or(false, |(n, _)| n == remote_ns) { to_remote.push(Op::Wr { wid, id, prop, value }); }
                        else { to_seat.push(Op::Res { wid, refused: Some(format!("not a node of {remote_ns}: {id}")) }); }
                    }
                    Event::Op(Op::Res { wid, refused }) => to_remote.push(Op::Res { wid, refused }),
                    Event::Op(op @ (Op::Sub { .. } | Op::Unsub { .. } | Op::Read { .. } | Op::Query { .. } | Op::Resync { .. } | Op::Pause { .. })) => {
                        // what the peer keeps subscribed is remembered, for the next remote of an `own` bridge
                        match &op {
                            Op::Sub { target, .. } => { peer_subs.retain(|o| !matches!(o, Op::Sub { target: t, .. } if t == target)); peer_subs.push(op.clone()); }
                            Op::Unsub { target } => peer_subs.retain(|o| !matches!(o, Op::Sub { target: t, .. } if t == target)),
                            _ => {}
                        }
                        to_remote.push(op)
                    }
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
            if from_remote(events, &remote_ns, &wire, &mut table, &mut subs, &mut to_seat, &mut to_remote) { done = true; }
        }
        if tcp.is_closed() { done = true; }
        // reclaiming slots (docs/shared-memory.md, section 4b): read the count of the seat's removals BEFORE the pass that reads what the remote subscribed to, and
        // say it has been seen after; and give this table's Gone slots the seat has acknowledged to the cells that wait for one
        if reader.is_none() { reader = CellsReader::attach(format!("/gl-{}-{read}", cfg.peer)).ok(); }   // `own`: the peer makes its table when it has seen the hello
        if let Some(reader) = &reader {
            let seen = Reclaim::before(reader);
            subs.relay(reader, cfg.spins, cfg.depth, &wire, &mut to_remote);
            if let Err(e) = reclaim.after(seen, reader, &mut table.cells, cfg.spins, cfg.depth) { if !ack_failed { ack_failed = true; eprintln!("graphlink-bridge: reclaiming slots: {e}"); } }
        }
        if !table.pending.is_empty() { table.retry(); }
        if !to_remote.is_empty() { if let Ok(f) = remote.send(std::mem::take(&mut to_remote)) { let _ = tcp.send(&f); } }
        // what the remote asked waits for the rings side's link to open: with `own` a remote can write before the peer has answered the hello, and the write must not be lost
        if !to_seat.is_empty() && seat.is_open() { if let Ok(f) = seat.send(std::mem::take(&mut to_seat)) { let _ = ctl.send(&f); } }
        if !done { nap(); }
    }

    // either end went: tell the other and end. With `own` the peer is not told when the REMOTE went: its link stays open for the next remote
    if let Ok(f) = remote.send(vec![Op::Bye { why: "the seat went".into() }]) { let _ = tcp.send(&f); }
    if own && !ctl.is_closed() && seat.is_open() {
        table.retire_all();   // what that remote made goes with it
        kept = Some((seat, table, reader, remote_ns, peer_subs));
        continue;
    }
    if let Ok(f) = seat.send(vec![Op::Bye { why: "the remote went".into() }]) { let _ = ctl.send(&f); }
    ctl.flush();
    break;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// the seat of Memo's size: 8192 cells, a few hundred live under a hundred nodes of a namespace the remote subscribed to by prefix
    fn full_table(name: &str) -> (Cells, CellsReader) {
        let mut sc = Cells::create(name, 8192, 128, 4096, 1).unwrap();
        for n in 0..100 {
            for p in 0..6 { sc.put(&format!("peer::Msg:{n}\u{1}prop{p}"), 1.0, &json!("x".repeat(600))).unwrap(); }
            sc.put(&format!("peer::Msg:{n}\u{1}"), 1.0, &json!(null)).unwrap();
        }
        let rd = CellsReader::attach(name).unwrap();
        (sc, rd)
    }

    /// a bridge connected to an idle peer must cost next to nothing: the relay of a table where nothing changed since it was last sent may not read the whole table for every node, every 5 ms
    /// (found on the seat of Memo: two bridges at 64% of a core each, 26 minutes, nothing happening). The budget is a proposal, not approved: one relay of an unchanged table under 3 ms
    #[test]
    fn a_relay_of_a_table_that_did_not_change_is_cheap() {
        let name = format!("/gl-t{}x{}", std::process::id() % 100000, 1);
        let (_sc, rd) = full_table(&name);
        let wire = Wire { name: "peer".into(), named: false };
        let mut subs = Subs::default();
        subs.add(Target::Prefix("peer::".into()), None);
        let mut out = vec![];
        subs.relay(&rd, 1000, 8, &wire, &mut out);   // the first relay sends everything
        assert!(!out.is_empty(), "the first relay sends the cells");
        let t = Instant::now();
        let rounds = 20;
        for _ in 0..rounds { out.clear(); subs.relay(&rd, 1000, 8, &wire, &mut out); assert!(out.is_empty(), "nothing changed, nothing is sent"); }
        let each = t.elapsed() / rounds;
        let _ = graphlink_shm::remove_region(&name);
        assert!(each < Duration::from_millis(3), "one relay of an unchanged table took {each:?}: the bridge would spin at 5 ms a round");
    }

    /// the skip must never hide a change: a cell written after a pass that found nothing new is sent by the next relay, and a new subscription reads the table again
    #[test]
    fn a_write_after_an_idle_pass_is_still_relayed() {
        let name = format!("/gl-t{}x{}", std::process::id() % 100000, 2);
        let (mut sc, rd) = full_table(&name);
        let wire = Wire { name: "peer".into(), named: false };
        let mut subs = Subs::default();
        subs.add(Target::Prefix("peer::".into()), None);
        let mut out = vec![];
        subs.relay(&rd, 1000, 8, &wire, &mut out);
        out.clear();
        subs.relay(&rd, 1000, 8, &wire, &mut out);
        assert!(out.is_empty(), "an idle pass sends nothing");
        sc.put("peer::Msg:7\u{1}prop3", 2.0, &json!("changed")).unwrap();
        subs.relay(&rd, 1000, 8, &wire, &mut out);
        assert!(out.iter().any(|o| matches!(o, Op::Val { id, .. } if id == "peer::Msg:7")), "the changed cell goes out: {out:?}");
        out.clear();
        subs.add(Target::Id("peer::Msg:9".into()), None);
        subs.relay(&rd, 1000, 8, &wire, &mut out);
        assert!(out.iter().any(|o| matches!(o, Op::Val { id, .. } if id == "peer::Msg:9")), "a new subscription sends the node's values again: {out:?}");
        let _ = graphlink_shm::remove_region(&name);
    }
}
