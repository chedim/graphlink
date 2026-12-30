//! graphlink: a debugging tool and a demo peer for graphlink-core.
//!
//!   graphlink serve <addr> --ns <namespace> --nodes <file.json> --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n> [--secret-file <file>]   (protocol v2: the four numbers are the owner's, no defaults) own the nodes of the file ({id: {prop: value}}) and answer peers; with a secret a peer's hello must carry a token (below)
//!   graphlink watch <addr> <id> --reassembly-bytes <n>  |  graphlink watch <addr> --prefix <prefix> --reassembly-bytes <n>   print each value of the nodes as one JSON line, the current one first
//!   graphlink write <addr> <id> <prop> <json>                      write a prop of a node (prints `ok` or `refused: why`; exit 1 when refused)
//!   serve also takes `--tls-dir <dir>` (speak TLS: a self-signed certificate is made there at the first run) and `--tls-san <name>` (more names for it); watch and write take `--tls-cert <file>` (trust exactly that certificate) and `--tls-name <name>`
//!   graphlink token mint --secret-file <file> --sub <sub> --ns <namespace> --ttl <seconds>   print a token that lets its holder own <namespace> (the life is required: no default)
//!   watch and write take `--token-file <file>` (the token their hello carries) and `--ns <namespace>` (what their hello says; default graphlink-cli)
use std::collections::BTreeMap;
use std::io::Write;
use std::process::exit;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use graphlink_auth::{check_hello, mint_with};
use graphlink_core::coalesce::{Owner, OwnerLimits, State};
use graphlink_core::frame::{Op, QueryBy, ValBody, V2};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{Change, ReaderLimits, Replica};
use graphlink_core::transport::Transport;
use graphlink_net::{Listener, Tcp};
use serde_json::{json, Map, Value as J};

fn usage(msg: &str) -> ! {
    eprintln!("{msg}\nusage:\n  graphlink serve <addr> --ns <namespace> --nodes <file.json> [--secret-file <file>] [--tls-dir <dir>] [--tls-san <name>]\n  graphlink watch <addr> <id> | --prefix <prefix> [--token-file <file>] [--ns <namespace>] [--tls-cert <file>] [--tls-name <name>]\n  graphlink write <addr> <id> <prop> <json> [--token-file <file>] [--ns <namespace>] [--tls-cert <file>] [--tls-name <name>]\n  graphlink token mint --secret-file <file> --sub <sub> --ns <namespace> --ttl <seconds>");
    exit(2)
}

fn me(ns: &str, initiator: bool) -> Me {
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    Me { ns: ns.into(), build: format!("graphlink-cli {}", env!("CARGO_PKG_VERSION")), epoch, support: vec![V2], initiator }
}

/// take `--name <value>` out of the arguments (anywhere), and give the value
fn take(args: &[String], name: &str) -> (Vec<String>, Option<String>) {
    let mut rest = vec![];
    let mut value = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == name { value = Some(args.get(i + 1).cloned().unwrap_or_else(|| usage(&format!("{name} needs a value")))); i += 2; } else { rest.push(args[i].clone()); i += 1; }
    }
    (rest, value)
}

fn read_secret(path: &str) -> Vec<u8> {
    std::fs::read_to_string(path).unwrap_or_else(|e| { eprintln!("cannot read {path}: {e}"); exit(1) }).trim().as_bytes().to_vec()
}

fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

fn token_mint(args: &[String]) {
    let (args, secret) = take(args, "--secret-file");
    let (args, sub) = take(&args, "--sub");
    let (args, ns) = take(&args, "--ns");
    let (args, ttl) = take(&args, "--ttl");
    if let Some(extra) = args.first() { usage(&format!("unknown option {extra}")); }
    let secret = secret.unwrap_or_else(|| usage("token mint needs --secret-file"));
    let sub = sub.unwrap_or_else(|| usage("token mint needs --sub"));
    let ns = ns.unwrap_or_else(|| usage("token mint needs --ns"));
    let ttl: f64 = ttl.unwrap_or_else(|| usage("token mint needs --ttl (seconds; the life is the owner's number: there is no default)")).parse().unwrap_or_else(|_| usage("--ttl is a number of seconds"));
    match mint_with(&read_secret(&secret), &sub, &sub, &[("ns", json!(ns))], ttl, now()) {
        Ok(t) => println!("{t}"),
        Err(e) => { eprintln!("{e}"); exit(1) }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        Some("watch") => watch(&args[1..]),
        Some("write") => write(&args[1..]),
        Some("token") if args.get(1).map(String::as_str) == Some("mint") => token_mint(&args[2..]),
        _ => usage("a command is needed"),
    }
}

// ---- the four numbers of v2 (docs/events-v2.md): the owner's, no defaults ----------------------------------------------------------------------

/// the largest frame this tool sends: the size of the rings a seat's peers declare (65536) less the 4-byte length (a proposal, not approved; the library has no default)
const FRAME_LIMIT: usize = 65536 - 4;

struct V2Numbers { queue_bytes: usize, window: u64, stall_s: f64, reassembly_bytes: usize }

fn number<T: std::str::FromStr>(args: &[String], name: &str) -> (Vec<String>, T) {
    let (rest, v) = take(args, name);
    let v = v.unwrap_or_else(|| usage(&format!("{name} is required (a number of protocol v2; no default)")));
    let n = v.parse().unwrap_or_else(|_| usage(&format!("{name}: not a number: {v}")));
    (rest, n)
}

fn owner_numbers(args: &[String]) -> (Vec<String>, V2Numbers) {
    let (args, queue_bytes) = number(args, "--queue-bytes");
    let (args, window) = number(&args, "--window");
    let (args, stall_s) = number(&args, "--stall-s");
    let (args, reassembly_bytes) = number(&args, "--reassembly-bytes");
    (args, V2Numbers { queue_bytes, window, stall_s, reassembly_bytes })
}

// ---- serve ------------------------------------------------------------------------------------------------------------------------------------

struct Node { props: Map<String, J>, r: f64 }

/// what this peer owns
struct World(BTreeMap<String, Node>);
impl State for World {
    fn entity(&self, eid: &str) -> Option<(f64, Map<String, J>)> { self.0.get(eid).map(|n| (n.r, n.props.clone())) }
    fn is_exported(&self, eid: &str) -> bool { self.0.contains_key(eid) }
    fn exported_ids(&self) -> Vec<String> { self.0.keys().cloned().collect() }
}

struct Conn { tcp: Tcp, link: Link, owner: Owner, round: u64, dead: bool }

fn val(id: &str, node: &Node, props: &[String], rid: String) -> Op {
    let body: Map<String, J> = node.props.iter().filter(|(k, _)| props.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    Op::Val { id: id.to_string(), r: node.r, t: None, rid: Some(rid), body: ValBody::Props(J::Object(body)) }
}

fn serve(args: &[String]) {
    let addr = args.first().unwrap_or_else(|| usage("serve needs an address"));
    let (rest, v2) = owner_numbers(&args[1..]);
    let (mut ns, mut file, mut secret_file, mut tls_dir) = (None, None, None, None);
    let mut sans: Vec<String> = vec![];
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() { "--ns" => { ns = rest.get(i + 1); i += 2; } "--nodes" => { file = rest.get(i + 1); i += 2; } "--secret-file" => { secret_file = rest.get(i + 1); i += 2; } "--tls-dir" => { tls_dir = rest.get(i + 1); i += 2; } "--tls-san" => { if let Some(v) = rest.get(i + 1) { sans.push(v.clone()); } i += 2; } other => usage(&format!("unknown option {other}")) }
    }
    let ns = ns.unwrap_or_else(|| usage("serve needs --ns"));
    let file = file.unwrap_or_else(|| usage("serve needs --nodes"));
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| { eprintln!("cannot read {file}: {e}"); exit(1) });
    let parsed: J = serde_json::from_str(&text).unwrap_or_else(|e| { eprintln!("{file} is not JSON: {e}"); exit(1) });
    let mut world = World(parsed.as_object().unwrap_or_else(|| { eprintln!("{file} must be an object of nodes"); exit(1) })
        .iter().map(|(id, p)| (id.clone(), Node { props: p.as_object().cloned().unwrap_or_default(), r: 1.0 })).collect());

    let secret: Option<Vec<u8>> = secret_file.map(|p| read_secret(p));
    let mut listener = Listener::bind(addr.as_str()).unwrap_or_else(|e| { eprintln!("cannot listen on {addr}: {e}"); exit(1) });
    if let Some(dir) = tls_dir {
        let dir = std::path::Path::new(dir);
        graphlink_net::tls::make_certs(dir, &graphlink_net::tls::sans_for(listener.local_addr().unwrap().ip(), &sans)).unwrap_or_else(|e| { eprintln!("{e}"); exit(1) });
        let server = graphlink_net::tls::TlsServer::from_files(&dir.join("cert.pem"), &dir.join("key.pem")).unwrap_or_else(|e| { eprintln!("{e}"); exit(1) });
        listener = listener.with_tls(server);
    }
    println!("listening {}", listener.local_addr().unwrap());
    std::io::stdout().flush().ok();

    let t0 = Instant::now();
    let limits = OwnerLimits { queue_bytes: v2.queue_bytes, window: v2.window, stall_s: v2.stall_s, frame_limit: FRAME_LIMIT };
    let mut conns: Vec<Conn> = vec![];
    loop {
        while let Ok(Some(mut tcp)) = listener.accept() {
            let mut link = Link::new(me(ns, false));
            let _ = tcp.send(&link.open());
            conns.push(Conn { tcp, link, owner: Owner::new(limits, V2, t0.elapsed().as_secs_f64()), round: 1, dead: false });
        }
        let mut changed: Vec<String> = vec![];
        for c in conns.iter_mut() {
            while let Ok(Some(frame)) = c.tcp.recv() {
                let (events, reply) = c.link.receive(frame);
                if let Some(r) = reply { let _ = c.tcp.send(&r); }
                for ev in events {
                    // with a secret, a hello must carry a token that verifies and names the namespace the hello says; otherwise `bye`, `refused: auth`, and the connection ends
                    if let (Event::Opened { peer_ns, peer_token, .. }, Some(secret)) = (&ev, secret.as_ref()) {
                        if let Err(why) = check_hello(peer_token.as_deref(), peer_ns, &[ns.as_str()], secret, now()) {
                            eprintln!("graphlink: hello of {peer_ns:?} refused: {why}");
                            if let Ok(f) = c.link.send(vec![Op::Bye { why: "refused: auth".into() }]) { let _ = c.tcp.send(&f); }
                            c.dead = true;
                            break;
                        }
                    }
                    if let Event::Opened { .. } = &ev { c.owner.join(&world); continue; }
                    let Event::Op(op) = ev else { continue };
                    let mut out: Vec<Op> = vec![];
                    match op {
                        Op::Read { id, props, rid } => out.push(match world.0.get(&id) {
                            Some(n) => val(&id, n, &props, rid),
                            None => Op::Val { id, r: 0.0, t: None, rid: Some(rid), body: ValBody::Gone },
                        }),
                        Op::Wr { wid, id, prop, value } => match world.0.get_mut(&id) {
                            Some(n) => { n.props.insert(prop, value); n.r += 1.0; changed.push(id); out.push(Op::Res { wid, refused: None }); }
                            None => out.push(Op::Res { wid, refused: Some(format!("no such node: {id}")) }),
                        },
                        // the batch of one setter run: all or nothing, one receipt
                        Op::WrBatch { wid, writes } => match writes.iter().find(|(id, _, _)| !world.0.contains_key(id)) {
                            Some((id, _, _)) => out.push(Op::Res { wid, refused: Some(format!("no such node: {id}")) }),
                            None => {
                                for (id, prop, value) in writes { if let Some(n) = world.0.get_mut(&id) { n.props.insert(prop, value); n.r += 1.0; changed.push(id); } }
                                out.push(Op::Res { wid, refused: None });
                            }
                        },
                        Op::Query { qid, by, after, limit } => {
                            let mut ids: Vec<&String> = world.0.keys().filter(|id| match &by { QueryBy::Prefix(p) => id.starts_with(p.as_str()), QueryBy::Class(c) => id.split("::").nth(1).and_then(|rest| rest.split(':').next()) == Some(c.as_str()) }).collect();
                            if let Some(a) = &after { ids.retain(|id| id.as_str() > a.as_str()); }
                            let total = ids.len() as u64;
                            let take = limit.unwrap_or(u64::MAX) as usize;
                            let more = ids.len() > take;
                            ids.truncate(take);
                            let next = if more { ids.last().map(|s| s.to_string()) } else { None };
                            out.push(Op::Page { qid, rows: ids.iter().map(|id| json!({"id": id})).collect(), next, total: Some(total) });
                        }
                        _ => {}
                    }
                    if !out.is_empty() { if let Ok(f) = c.link.send(out) { let _ = c.tcp.send(&f); } }
                }
            }
        }
        // every connection hears of what changed, once per turn, coalesced by its own owner
        for c in conns.iter_mut().filter(|c| c.link.is_open() && !c.dead) {
            for id in &changed { c.owner.changed(id); }
            c.owner.commit(c.round); c.round += 1;
            let pending = c.tcp.pending_bytes();
            for f in c.owner.pump(&world, &mut c.link, pending, t0.elapsed().as_secs_f64()) { let _ = c.tcp.send(&f); }
            if c.link.ack_due() { if let Ok(f) = c.link.ack_frame() { let _ = c.tcp.send(&f); } }
        }
        conns.retain(|c| !c.tcp.is_closed() && !c.dead);
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---- the client side: connect, open, wait for the peer's hello --------------------------------------------------------------------------------

fn connect(addr: &str, ns: &str, token_file: Option<&str>, tls: (Option<String>, Option<String>)) -> (Tcp, Link) {
    let mut tcp = match tls.0 {
        None => Tcp::connect(addr),
        Some(cert) => {
            let client = graphlink_net::tls::TlsClient::trusting(std::path::Path::new(&cert)).unwrap_or_else(|e| { eprintln!("{e}"); exit(1) });
            Tcp::connect_tls(addr, tls.1.as_deref().unwrap_or(graphlink_net::tls::host_of(addr)), &client)
        }
    }.unwrap_or_else(|e| { eprintln!("cannot connect to {addr}: {e}"); exit(1) });
    let mut link = Link::new(me(ns, true));
    if let Some(f) = token_file { link = link.with_token(std::fs::read_to_string(f).unwrap_or_else(|e| { eprintln!("cannot read {f}: {e}"); exit(1) }).trim().to_string()); }
    tcp.send(&link.open()).ok();
    let end = Instant::now() + Duration::from_secs(5);
    while !link.is_open() {
        if Instant::now() > end { eprintln!("{addr} did not answer the hello"); exit(1) }
        match tcp.recv() {
            Ok(Some(f)) => {
                let (events, reply) = link.receive(f);
                if let Some(r) = reply { tcp.send(&r).ok(); }
                if let Some(Event::Failed { why }) = events.iter().find(|e| matches!(e, Event::Failed { .. })) { eprintln!("{why}"); exit(1) }
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => { eprintln!("{e}"); exit(1) }
        }
    }
    (tcp, link)
}

fn watch(args: &[String]) {
    let (args, token_file) = take(args, "--token-file");
    let (args, ns) = take(&args, "--ns");
    let (args, tls_cert) = take(&args, "--tls-cert");
    let (args, tls_name) = take(&args, "--tls-name");
    let (args, reassembly_bytes) = number::<usize>(&args, "--reassembly-bytes");
    let args = &args[..];
    let addr = args.first().unwrap_or_else(|| usage("watch needs an address"));
    let prefix: Option<String> = match (args.get(1).map(String::as_str), args.get(2)) {
        (Some("--prefix"), Some(p)) => Some(p.clone()),
        (Some(id), None) if !id.starts_with("--") => None,
        _ => usage("watch needs an id, or --prefix <prefix>"),
    };
    let wanted = |id: &str| match &prefix { Some(p) => id.starts_with(p.as_str()), None => id == args[1] };
    let (mut tcp, mut link) = connect(addr, ns.as_deref().unwrap_or("graphlink-cli"), token_file.as_deref(), (tls_cert.clone(), tls_name.clone()));
    let mut replica = Replica::new(ReaderLimits { reassembly_bytes });
    loop {
        match tcp.recv() {
            Ok(Some(f)) => {
                let (events, reply) = link.receive(f);
                if let Some(r) = reply { tcp.send(&r).ok(); }
                for ev in events {
                    match ev {
                        Event::Op(op @ (Op::Val { .. } | Op::End { .. } | Op::Chunk { .. })) => {
                            for ch in replica.apply(&op) {
                                let o = match ch {
                                    Change::Value { eid, .. } if wanted(&eid) => {
                                        let Some(e) = replica.get(&eid) else { continue };
                                        json!({"id": eid, "r": e.r, "props": json!(e.props)})
                                    }
                                    Change::Gone { eid } if wanted(&eid) => json!({"id": eid, "r": 0.0, "gone": true}),
                                    Change::Refused { eid, why } if wanted(&eid) => json!({"id": eid, "r": 0.0, "refused": why}),
                                    _ => continue,
                                };
                                println!("{o}");
                                std::io::stdout().flush().ok();
                            }
                        }
                        Event::Closed { .. } | Event::Failed { .. } => return,
                        _ => {}
                    }
                }
                if link.ack_due() { if let Ok(f) = link.ack_frame() { tcp.send(&f).ok(); } }
            }
            Ok(None) => { if tcp.is_closed() { return; } std::thread::sleep(Duration::from_millis(5)); }
            Err(e) => { eprintln!("{e}"); exit(1) }
        }
    }
}

fn write(args: &[String]) {
    let (args, token_file) = take(args, "--token-file");
    let (args, ns) = take(&args, "--ns");
    let (args, tls_cert) = take(&args, "--tls-cert");
    let (args, tls_name) = take(&args, "--tls-name");
    let args = &args[..];
    if args.len() != 4 { usage("write needs <addr> <id> <prop> <json>"); }
    let value: J = serde_json::from_str(&args[3]).unwrap_or_else(|e| usage(&format!("the value is not JSON: {e}")));
    let (mut tcp, mut link) = connect(&args[0], ns.as_deref().unwrap_or("graphlink-cli"), token_file.as_deref(), (tls_cert.clone(), tls_name.clone()));
    tcp.send(&link.send(vec![Op::Wr { wid: "w1".into(), id: args[1].clone(), prop: args[2].clone(), value }]).unwrap()).ok();
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        match tcp.recv() {
            Ok(Some(f)) => {
                let (events, _) = link.receive(f);
                for ev in events {
                    if let Event::Closed { why } = &ev { println!("refused: {why}"); exit(1) }
                    if let Event::Op(Op::Res { refused, .. }) = ev {
                        tcp.send(&link.send(vec![Op::Bye { why: "done".into() }]).unwrap()).ok();
                        match refused { None => { println!("ok"); return; } Some(why) => { println!("refused: {why}"); exit(1) } }
                    }
                }
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => { eprintln!("{e}"); exit(1) }
        }
    }
    eprintln!("no answer"); exit(1)
}
