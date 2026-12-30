//! The router, end to end: a client that seeks a namespace reaches the owner through one router or a chain of them; a loop and a missing route end the link. The owner is played
//! in-process (graphlink-core + graphlink-net); the routers are the `graphlink-router` binary (built by `cargo test --workspace`).
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use graphlink_core::frame::{Op, QueryBy, Seek, Target, ValBody, V2, V3};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_net::{Listener, Tcp};
use serde_json::{json, Map, Value as J};

const ROUTER: &str = env!("CARGO_BIN_EXE_graphlink-router");

struct Kill(Child);
impl Drop for Kill { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }

// ---- an owner in-process: a TCP listener that serves a fixed set of nodes ----------------------------------------------------------------

fn hits(t: &Target, id: &str) -> bool { match t { Target::Id(i) => i == id, Target::Prefix(p) => id.starts_with(p.as_str()) } }

fn val(id: &str, props: &BTreeMap<String, J>, want: Option<&Vec<String>>, rid: Option<String>) -> Op {
    let body: Map<String, J> = match want {
        None => props.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Some(ws) => props.iter().filter(|(k, _)| ws.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect(),
    };
    Op::Val { id: id.to_string(), r: 1.0, t: None, rid, body: ValBody::Props(J::Object(body)) }
}

struct Owner { addr: String }
fn owner(ns: &str, nodes: Vec<(&str, &str, J)>) -> Owner {
    let l = Listener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let ns = ns.to_string();
    let mut map: BTreeMap<String, BTreeMap<String, J>> = BTreeMap::new();
    for (id, prop, v) in nodes { map.entry(id.to_string()).or_default().insert(prop.to_string(), v); }
    std::thread::spawn(move || {
        let mut conns: Vec<(Tcp, Link)> = vec![];
        loop {
            while let Ok(Some(mut tcp)) = l.accept() {
                let mut link = Link::new(Me { ns: ns.clone(), build: "owner".into(), epoch: 1.0, support: vec![V2], initiator: false });
                let _ = tcp.send(&link.open());
                conns.push((tcp, link));
            }
            for (tcp, link) in conns.iter_mut() {
                while let Ok(Some(f)) = tcp.recv() {
                    let (events, reply) = link.receive(f);
                    if let Some(r) = reply { let _ = tcp.send(&r); }
                    for ev in events {
                        let Event::Op(op) = ev else { continue };
                        let mut out: Vec<Op> = vec![];
                        match op {
                            Op::Sub { target, props, .. } => for (id, ps) in &map { if hits(&target, id) { out.push(val(id, ps, props.as_ref(), None)); } },
                            Op::Read { id, props, rid } => out.push(match map.get(&id) {
                                Some(ps) => val(&id, ps, Some(&props), Some(rid)),
                                None => Op::Val { id, r: 0.0, t: None, rid: Some(rid), body: ValBody::Gone },
                            }),
                            Op::Wr { wid, id, prop, value } => match map.get_mut(&id) {
                                Some(ps) => { ps.insert(prop, value); out.push(Op::Res { wid, refused: None }); }
                                None => out.push(Op::Res { wid, refused: Some(format!("no such node: {id}")) }),
                            },
                            Op::Query { qid, by, .. } => {
                                let ids: Vec<&String> = map.keys().filter(|id| match &by { QueryBy::Prefix(p) => id.starts_with(p.as_str()), QueryBy::Class(c) => id.split("::").nth(1).and_then(|r| r.split(':').next()) == Some(c.as_str()) }).collect();
                                out.push(Op::Page { qid, rows: ids.iter().map(|id| json!({"id": id})).collect(), next: None, total: Some(ids.len() as u64) });
                            }
                            _ => {}
                        }
                        if !out.is_empty() { if let Ok(f) = link.send(out) { let _ = tcp.send(&f); } }
                    }
                }
            }
            conns.retain(|(t, _)| !t.is_closed());
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    Owner { addr }
}

// ---- the router binary --------------------------------------------------------------------------------------------------------------------

fn router(name: &str, on: &str, routes: &[(&str, &str)]) -> (Kill, String) {
    try_router(name, on, routes).unwrap_or_else(|line| panic!("the first line was {line:?}"))
}

// Err(first line) when the router did not start listening (a port picked by `free_port` can be taken by another test between the pick and the bind)
fn try_router(name: &str, on: &str, routes: &[(&str, &str)]) -> Result<(Kill, String), String> {
    let mut cmd = Command::new(ROUTER);
    cmd.args(["listen", on, "--name", name]);
    for (ns, a) in routes { cmd.args(["--route", &format!("{ns}={a}")]); }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("the graphlink-router binary is not built: run `cargo test --workspace`");
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    let addr = match line.trim().strip_prefix("listening ") { Some(a) => a.to_string(), None => return Err(line) };
    Ok((Kill(child), addr))
}

fn free_port() -> u16 { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() }

// ---- the client: a host resolver opening a link with a seek -------------------------------------------------------------------------------

fn client(addr: &str, ns: &str) -> (Tcp, Link, Vec<Event>) {
    let mut tcp = Tcp::connect(addr).unwrap();
    let mut link = Link::new(Me { ns: "membrane".into(), build: "resolver".into(), epoch: 1.0, support: vec![V2, V3], initiator: true })
        .with_seek(Seek { ns: ns.into(), ttl: 8, path: vec![] });
    let _ = tcp.send(&link.open());
    let mut events = vec![];
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(Some(f)) = tcp.recv() {
            let (evs, reply) = link.receive(f);
            if let Some(r) = reply { let _ = tcp.send(&r); }
            events.extend(evs);
            if events.iter().any(|e| matches!(e, Event::Opened { .. } | Event::Failed { .. } | Event::Closed { .. })) { break; }
        }
        assert!(Instant::now() < end, "the router never answered a seek");
        std::thread::sleep(Duration::from_millis(5));
    }
    (tcp, link, events)
}

fn until(tcp: &mut Tcp, link: &mut Link, events: &mut Vec<Event>, ms: u64, done: impl Fn(&[Event]) -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        while let Ok(Some(f)) = tcp.recv() {
            let (evs, reply) = link.receive(f);
            if let Some(r) = reply { let _ = tcp.send(&r); }
            events.extend(evs);
        }
        if done(events) { return true; }
        if Instant::now() > end { return false; }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn prop(events: &[Event], id: &str, prop: &str) -> Option<J> {
    events.iter().rev().find_map(|e| if let Event::Op(Op::Val { id: i, body: ValBody::Props(p), .. }) = e {
        if i == id { p.get(prop).cloned() } else { None }
    } else { None })
}

// ---- tests ---------------------------------------------------------------------------------------------------------------------------------

#[test]
fn a_client_seeking_a_namespace_reaches_the_owner_through_one_router() {
    let o = owner("kitchen", vec![ ("kitchen::Lamp:desk", "power", json!("off"))]);
    let (_r, addr) = router("r1", "127.0.0.1:0", &[("kitchen", &o.addr)]);
    let (mut tcp, mut link, mut ev) = client(&addr, "kitchen");
    assert!(ev.iter().any(|e| matches!(e, Event::Opened { peer_ns, .. } if peer_ns == "kitchen")), "the router fronts kitchen: {ev:?}");
    let _ = tcp.send(&link.send(vec![Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None }]).unwrap());
    assert!(until(&mut tcp, &mut link, &mut ev, 10000, |es| prop(es, "kitchen::Lamp:desk", "power") == Some(json!("off"))), "no value through the router: {ev:?}");
}

#[test]
fn a_read_through_the_router_comes_back_with_its_rid() {
    let o = owner("kitchen", vec![ ("kitchen::Lamp:desk", "level", json!(3))]);
    let (_r, addr) = router("r1", "127.0.0.1:0", &[("kitchen", &o.addr)]);
    let (mut tcp, mut link, mut ev) = client(&addr, "kitchen");
    let _ = tcp.send(&link.send(vec![Op::Read { id: "kitchen::Lamp:desk".into(), props: vec!["level".into()], rid: "r9".into() }]).unwrap());
    assert!(until(&mut tcp, &mut link, &mut ev, 10000, |es| es.iter().any(|e| matches!(e, Event::Op(Op::Val { id, rid: Some(r), body: ValBody::Props(p), .. }) if id == "kitchen::Lamp:desk" && r == "r9" && p.get("level") == Some(&json!(3))))), "{ev:?}");
}

#[test]
fn a_router_chain_reaches_the_owner_over_several_hops() {
    let o = owner("kitchen", vec![ ("kitchen::Lamp:desk", "power", json!("on"))]);
    let (_r2, a2) = router("r2", "127.0.0.1:0", &[("kitchen", &o.addr)]);
    let (_r1, a1) = router("r1", "127.0.0.1:0", &[("kitchen", &a2)]);
    let (mut tcp, mut link, mut ev) = client(&a1, "kitchen");
    let _ = tcp.send(&link.send(vec![Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None }]).unwrap());
    assert!(until(&mut tcp, &mut link, &mut ev, 10000, |es| prop(es, "kitchen::Lamp:desk", "power") == Some(json!("on"))), "no value over the chain: {ev:?}");
}

#[test]
fn a_loop_ends_the_link_instead_of_forwarding_for_ever() {
    let o = owner("kitchen", vec![ ("kitchen::Lamp:desk", "power", json!("on"))]);
    // the two ports are picked first and bound by the routers later: another test can take one in between, so a lost pick is retried with new ports
    let (_r1, _r2, a1) = (0..8).find_map(|_| {
        let (p1, p2) = (free_port(), free_port());
        let (a1, a2) = (format!("127.0.0.1:{p1}"), format!("127.0.0.1:{p2}"));
        let r2 = try_router("r2", &a2, &[("kitchen", &a1)]).ok()?;   // r2 sends kitchen back to r1
        let r1 = try_router("r1", &a1, &[("kitchen", &a2)]).ok()?;   // r1 sends kitchen to r2
        Some((r1.0, r2.0, a1))
    }).expect("no free pair of ports in 8 tries");
    let (mut tcp, mut link, mut ev) = client(&a1, "kitchen");
    assert!(until(&mut tcp, &mut link, &mut ev, 10000, |es| es.iter().any(|e| matches!(e, Event::Closed { .. } | Event::Failed { .. }))), "the loop never ended: {ev:?}");
    assert!(prop(&ev, "kitchen::Lamp:desk", "power").is_none(), "a value crossed a loop");
    drop(o);
}

#[test]
fn without_a_route_the_router_ends_the_link_and_says_so() {
    let (_r, addr) = router("r1", "127.0.0.1:0", &[]);
    let (mut tcp, mut link, mut ev) = client(&addr, "kitchen");
    assert!(until(&mut tcp, &mut link, &mut ev, 10000, |es| es.iter().any(|e| matches!(e, Event::Closed { .. }))), "the router should end a seek it cannot route: {ev:?}");
    assert!(ev.iter().any(|e| matches!(e, Event::Op(Op::Bye { why }) if why.contains("no route"))), "the router should say no route: {ev:?}");
}

#[test]
fn a_ttl_of_zero_is_refused_before_any_hop() {
    let o = owner("kitchen", vec![ ("kitchen::Lamp:desk", "power", json!("on"))]);
    let (_r, addr) = router("r1", "127.0.0.1:0", &[("kitchen", &o.addr)]);
    let mut tcp = Tcp::connect(addr.as_str()).unwrap();
    let mut link = Link::new(Me { ns: "membrane".into(), build: "resolver".into(), epoch: 1.0, support: vec![V2, V3], initiator: true })
        .with_seek(Seek { ns: "kitchen".into(), ttl: 0, path: vec![] });
    let _ = tcp.send(&link.open());
    let mut ev = vec![];
    assert!(until(&mut tcp, &mut link, &mut ev, 10000, |es| es.iter().any(|e| matches!(e, Event::Op(Op::Bye { why }) if why.contains("ttl")))), "{ev:?}");
}

#[test]
fn a_listen_address_that_is_not_loopback_needs_allow_remote_and_a_secret() {
    let o = Command::new(ROUTER).args(["listen", "0.0.0.0:0", "--name", "r1"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--allow-remote"), "{}", String::from_utf8_lossy(&o.stderr));
}
