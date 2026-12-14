//! graphlink-router: a transparent router for GraphLink. A client opens a link and says, in its `hello` (protocol v3), the namespace it wants to reach (`seek`); the router answers that
//! link as if it were the owner of that namespace and forwards the client's ops to the next hop. The next hop is the owner itself or another router (from the static route table), which
//! seeks on in turn; the owner never learns a router was involved, and neither does the graph. Loop prevention rides in `seek`: its `path` lists the routers already on the way, and a
//! router that finds its own name there refuses; `ttl` is spent one per router.
//!
//!   graphlink-router listen <addr> --name <router-name> [--route <ns>=<addr>]... [--secret-file <f>] [--allow-remote]
//!
//! `--route kitchen=127.0.0.1:7000` sends a seek for `kitchen` (or any `kitchen::...` id) to that address; the longest matching route wins. A router listens on a loopback address
//! unless `--allow-remote` is given, and `--allow-remote` needs `--secret-file` (like the bridge): every client hello's token is checked, and it must name the client's namespace. The
//! client's token is forwarded to the next hop, so the owner still authenticates the original requester. Sans-I/O in spirit: one thread, a poll loop, no blocking on a peer.
use std::process::exit;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use graphlink_auth::check_hello;
use graphlink_core::frame::{Frame, Op, Seek, VERSION, V3};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_net::{Listener, Tcp};

fn usage(msg: &str) -> ! {
    eprintln!("{msg}\nusage:\n  graphlink-router listen <addr> --name <router-name> [--route <ns>=<addr>]... [--secret-file <f>] [--allow-remote]");
    exit(2)
}

struct Config { name: String, addr: String, routes: Vec<(String, String)>, secret_file: Option<String> }

impl Config {
    /// The longest route whose prefix covers `ns`: an exact namespace, or a prefix followed by `::`. A bare substring is not a match (`kitchen` does not cover `kitchenette`).
    fn route(&self, ns: &str) -> Option<&str> {
        self.routes.iter()
            .filter(|(p, _)| ns == p || (ns.starts_with(p.as_str()) && ns[p.len()..].starts_with("::")))
            .max_by_key(|(p, _)| p.len())
            .map(|(_, a)| a.as_str())
    }
}

fn parse(args: &[String]) -> Config {
    if args.first().map(String::as_str) != Some("listen") { usage("the command is `listen`"); }
    let addr = args.get(1).filter(|a| !a.starts_with("--")).unwrap_or_else(|| usage("listen needs an address")).clone();
    let (mut name, mut secret_file, mut allow_remote) = (None, None, false);
    let mut routes: Vec<(String, String)> = vec![];
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--allow-remote" => { allow_remote = true; i += 1; }
            "--name" => { name = Some(args.get(i + 1).unwrap_or_else(|| usage("--name needs a value")).clone()); i += 2; }
            "--secret-file" => { secret_file = Some(args.get(i + 1).unwrap_or_else(|| usage("--secret-file needs a value")).clone()); i += 2; }
            "--route" => {
                let r = args.get(i + 1).unwrap_or_else(|| usage("--route needs <ns>=<addr>"));
                let (ns, a) = r.split_once('=').unwrap_or_else(|| usage(&format!("--route is <ns>=<addr>, not {r}")));
                if ns.is_empty() || a.is_empty() { usage(&format!("--route is <ns>=<addr>, not {r}")); }
                routes.push((ns.to_string(), a.to_string()));
                i += 2;
            }
            o => usage(&format!("unknown option {o}")),
        }
    }
    let name = name.unwrap_or_else(|| usage("--name is required: it names this router on a seek's path"));
    if allow_remote && secret_file.is_none() { usage("--allow-remote needs --secret-file: a router open beyond loopback must check every client's token"); }
    if !allow_remote {
        use std::net::ToSocketAddrs;
        let loopback = addr.to_socket_addrs().map(|mut a| a.all(|x| x.ip().is_loopback())).unwrap_or(false);
        if !loopback { usage(&format!("{addr} is not a loopback address: a router listens on one only with --allow-remote")); }
    }
    Config { name, addr, routes, secret_file }
}

fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

fn me(ns: &str, initiator: bool) -> Me {
    Me { ns: ns.into(), build: format!("graphlink-router {}", env!("CARGO_PKG_VERSION")), epoch: now(), support: vec![VERSION, V3], initiator }
}

fn nap() { std::thread::sleep(Duration::from_millis(5)); }

/// One accepted client connection: its inbound link (fronting the namespace it seeks) and, once the route is chosen, the outbound link to the next hop.
struct Session {
    up: Tcp,
    up_link: Option<Link>,
    /// the client's own namespace (what the router says outward) and its token (forwarded, so the owner still authenticates the requester)
    client_ns: String,
    client_token: Option<String>,
    /// the namespace this session fronts and reaches
    target: String,
    down: Option<Down>,
    /// ops from the client that arrived before the next hop opened (they wait, in order)
    pending_up: Vec<Op>,
    closed: bool,
}

struct Down { tcp: Tcp, link: Link, opened: bool }

impl Session {
    fn new(tcp: Tcp) -> Session {
        Session { up: tcp, up_link: None, client_ns: String::new(), client_token: None, target: String::new(), down: None, pending_up: vec![], closed: false }
    }

    fn advance(&mut self, cfg: &Config, secret: Option<&[u8]>) {
        if self.closed { return; }
        if self.up.is_closed() { self.end("the client went"); return; }
        if self.up_link.is_none() { self.on_hello(cfg, secret); return; }
        self.pump();
    }

    /// The client speaks first: its hello says who it is and which namespace it seeks. Until then the router sends nothing.
    fn on_hello(&mut self, cfg: &Config, secret: Option<&[u8]>) {
        let Ok(Some(frame)) = self.up.recv() else { return };
        let Some((client_ns, seek, token)) = hello_of(&frame) else {
            // the first frame is not a hello: there is no link to say bye on, so the connection is simply dropped
            self.closed = true;
            return;
        };
        self.client_ns = client_ns.clone();
        self.client_token = token.clone();
        let front = seek.as_ref().map(|s| s.ns.clone()).unwrap_or_else(|| client_ns.clone());
        self.target = front.clone();
        // answer the client as the namespace it seeks (or, with no seek, as the client's own: a plain relay)
        let mut link = Link::new(me(&front, false));
        let (events, reply) = link.receive(frame);
        if let Some(r) = reply { let _ = self.up.send(&r); }
        let _ = self.up.send(&link.open());
        for ev in events { if let Event::Op(op) = ev { if !matches!(op, Op::Bye { .. }) { self.pending_up.push(op); } } }
        self.up_link = Some(link);
        let Some(seek) = seek else { self.end("routing needs a seek"); return; };
        if self.up_link.as_ref().map_or(true, |l| l.version() < V3) { self.end("routing needs protocol 3"); return; }
        if seek.ns.is_empty() || seek.ns.contains("::") { self.end("seek: a namespace is a non-empty name without `::`"); return; }
        if let Some(secret) = secret {
            if let Err(e) = check_hello(token.as_deref(), &client_ns, &[], secret, now()) {
                eprintln!("graphlink-router: hello of {client_ns:?} refused: {e}");
                self.end("refused: auth");
                return;
            }
        }
        // loops and lives: the router's own name may not already be on the way, and ttl is spent one per router
        if seek.path.iter().any(|p| p == &cfg.name) { self.end(&format!("loop: {} is already on the seek's path", cfg.name)); return; }
        if seek.ttl == 0 { self.end("ttl: too many hops"); return; }
        let child = Seek { ns: seek.ns.clone(), ttl: seek.ttl - 1, path: { let mut p = seek.path.clone(); p.push(cfg.name.clone()); p } };
        let Some(addr) = cfg.route(&seek.ns) else { self.end(&format!("no route: {}", seek.ns)); return; };
        let addr = addr.to_string();
        let mut down_tcp = match Tcp::connect(addr.as_str()) { Ok(t) => t, Err(e) => { self.end(&format!("cannot reach the next hop {addr}: {e}")); return; } };
        // outward the router is the client (same namespace, same token): the next hop authenticates the original requester, and seeks the same namespace
        let mut down_link = Link::new(me(&client_ns, true)).with_seek(child);
        if let Some(t) = &token { down_link = down_link.with_token(t.clone()); }
        let _ = down_tcp.send(&down_link.open());
        self.down = Some(Down { tcp: down_tcp, link: down_link, opened: false });
    }

    fn pump(&mut self) {
        self.poll_down();
        if !self.closed { self.poll_up(); }
    }

    fn poll_up(&mut self) {
        let mut to_down: Vec<Op> = vec![];
        let mut dead = false;
        if let Some(up) = self.up_link.as_mut() {
            while let Ok(Some(f)) = self.up.recv() {
                let (events, reply) = up.receive(f);
                if let Some(r) = reply { let _ = self.up.send(&r); }
                for ev in events {
                    match ev {
                        Event::Op(Op::Bye { .. }) => {}   // the link reports Closed for it next
                        Event::Op(op) => to_down.push(op),
                        Event::Closed { .. } | Event::Failed { .. } => dead = true,
                        _ => {}
                    }
                }
            }
        }
        if dead { self.end("the client's link closed"); return; }
        if to_down.is_empty() { return; }
        let opened = self.down.as_ref().map_or(false, |d| d.opened);
        if !opened { self.pending_up.extend(to_down); return; }
        if let Some(d) = self.down.as_mut() {
            match d.link.send(to_down) { Ok(f) => { let _ = d.tcp.send(&f); }, Err(_) => self.closed = true }
        }
    }

    fn poll_down(&mut self) {
        let mut to_up: Vec<Op> = vec![];
        let mut opened_now = false;
        let mut dead = false;
        let mut wrong_ns: Option<String> = None;
        if let Some(d) = self.down.as_mut() {
            while let Ok(Some(f)) = d.tcp.recv() {
                let (events, reply) = d.link.receive(f);
                if let Some(r) = reply { let _ = d.tcp.send(&r); }
                for ev in events {
                    match ev {
                        Event::Opened { peer_ns, .. } => {
                            if peer_ns != self.target { wrong_ns = Some(peer_ns); }
                            d.opened = true;
                            opened_now = true;
                        }
                        Event::Op(op) if !matches!(op, Op::Bye { .. }) => to_up.push(op),
                        Event::Closed { .. } | Event::Failed { .. } => dead = true,
                        _ => {}
                    }
                }
            }
        }
        if let Some(peer_ns) = wrong_ns { self.end(&format!("the next hop fronts {peer_ns:?}, not {:?}", self.target)); return; }
        if dead { self.end("the next hop closed"); return; }
        // the next hop is open: send what the client asked while it was still connecting
        if opened_now {
            let pending = std::mem::take(&mut self.pending_up);
            if !pending.is_empty() {
                if let Some(d) = self.down.as_mut() { if let Ok(f) = d.link.send(pending) { let _ = d.tcp.send(&f); } }
            }
        }
        if to_up.is_empty() { return; }
        if let Some(up) = self.up_link.as_mut() { if let Ok(f) = up.send(to_up) { let _ = self.up.send(&f); } }
    }

    /// Close both sides with a reason (the client sees `bye` on its link).
    fn end(&mut self, why: &str) {
        if self.closed { return; }
        self.closed = true;
        if let Some(up) = self.up_link.as_mut() { let f = up.bye(why); let _ = self.up.send(&f); }
        if let Some(d) = self.down.as_mut() { let f = d.link.bye(why); let _ = d.tcp.send(&f); }
    }
}

/// The `(ns, seek, token)` of a hello in `frame`, or `None` when the frame carries none.
fn hello_of(frame: &Frame) -> Option<(String, Option<Seek>, Option<String>)> {
    frame.ops.iter().find_map(|o| if let Op::Hello { ns, seek, token, .. } = o { Some((ns.clone(), seek.clone(), token.clone())) } else { None })
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = parse(&args);
    let secret: Option<Vec<u8>> = cfg.secret_file.as_deref().map(|p| std::fs::read_to_string(p).unwrap_or_else(|e| { eprintln!("graphlink-router: cannot read {p}: {e}"); exit(1) }).trim().as_bytes().to_vec());
    let listener = Listener::bind(cfg.addr.as_str()).unwrap_or_else(|e| { eprintln!("graphlink-router: cannot listen on {}: {e}", cfg.addr); exit(1) });
    println!("listening {}", listener.local_addr().unwrap());
    use std::io::Write;
    std::io::stdout().flush().ok();
    let mut sessions: Vec<Session> = vec![];
    loop {
        while let Ok(Some(tcp)) = listener.accept() { sessions.push(Session::new(tcp)); }
        let mut i = 0;
        while i < sessions.len() {
            sessions[i].advance(&cfg, secret.as_deref());
            if sessions[i].closed { sessions.swap_remove(i); } else { i += 1; }
        }
        nap();
    }
}
