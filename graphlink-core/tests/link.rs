//! The link state machine and the transport trait: two links over an in-memory pipe (docs/frames.md, "A link").
use graphlink_core::frame::{Frame, Op, Seek, Target, V3};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::{pipe, Transport};

fn me(ns: &str, support: &[u32]) -> Me { Me { ns: ns.into(), build: "t".into(), epoch: 1.0, support: support.to_vec(), initiator: false } }

/// move everything a link has to say through the transport, and what arrives back into the link; returns the events it produced
fn pump<T: Transport>(link: &mut Link, t: &mut T) -> Vec<Event> {
    let mut events = vec![];
    while let Some(f) = t.recv().unwrap() {
        let (ev, reply) = link.receive(f);
        events.extend(ev);
        if let Some(r) = reply { t.send(&r).unwrap(); }
    }
    events
}

fn open_pair(a_support: &[u32], b_support: &[u32]) -> (Link, Link, impl Transport, impl Transport) {
    let (mut ta, mut tb) = pipe();
    let (mut a, mut b) = (Link::new(me("seat", a_support)), Link::new(me("kitchen", b_support)));
    ta.send(&a.open()).unwrap();
    tb.send(&b.open()).unwrap();
    (a, b, ta, tb)
}

#[test]
fn two_links_open_with_a_hello_each_and_agree_on_the_highest_shared_version() {
    let (mut a, mut b, mut ta, mut tb) = open_pair(&[1, 2], &[2, 3]);
    let ea = pump(&mut a, &mut ta);
    let eb = pump(&mut b, &mut tb);
    assert!(matches!(&ea[..], [Event::Opened { peer_ns, version: 2, .. }] if peer_ns == "kitchen"), "{ea:?}");
    assert!(matches!(&eb[..], [Event::Opened { peer_ns, version: 2, .. }] if peer_ns == "seat"), "{eb:?}");
    assert!(a.is_open() && b.is_open());
}

#[test]
fn with_no_version_in_common_both_sides_fail_and_nothing_opens() {
    let (mut a, mut b, mut ta, mut tb) = open_pair(&[1], &[2]);
    let ea = pump(&mut a, &mut ta);
    assert!(matches!(&ea[..], [Event::Failed { .. }]), "{ea:?}");
    let eb = pump(&mut b, &mut tb);
    assert!(matches!(&eb[..], [Event::Failed { .. }]), "{eb:?}");
    // the failed op each side answered arrives at the other and is not a second event for a closed link
    assert!(!a.is_open() && !b.is_open());
    assert!(pump(&mut a, &mut ta).is_empty());
}

#[test]
fn ops_sent_after_open_arrive_in_order_numbered_and_acknowledged() {
    let (mut a, mut b, mut ta, mut tb) = open_pair(&[1], &[1]);
    pump(&mut a, &mut ta); pump(&mut b, &mut tb);
    let f1 = a.send(vec![Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: None, limit: None }]).unwrap();
    let f2 = a.send(vec![Op::Unsub { target: Target::Id("kitchen::Lamp:desk".into()) }]).unwrap();
    assert_eq!((f1.n, f2.n), (2, 3), "the hello was frame 1");
    ta.send(&f1).unwrap(); ta.send(&f2).unwrap();
    let eb = pump(&mut b, &mut tb);
    assert!(matches!(&eb[0], Event::Op(Op::Sub { .. })), "{eb:?}");
    assert!(matches!(&eb[1], Event::Op(Op::Unsub { .. })));
    let reply = b.send(vec![]).unwrap();
    assert_eq!(reply.ack, 3, "b has taken everything a sent");
}

#[test]
fn a_frame_taken_twice_gives_its_ops_once() {
    let (mut a, mut b, mut ta, mut tb) = open_pair(&[1], &[1]);
    pump(&mut a, &mut ta); pump(&mut b, &mut tb);
    let f = a.send(vec![Op::Unsub { target: Target::Id("e".into()) }]).unwrap();
    ta.send(&f).unwrap(); ta.send(&f).unwrap();
    let eb = pump(&mut b, &mut tb);
    assert_eq!(eb.iter().filter(|e| matches!(e, Event::Op(_))).count(), 1, "{eb:?}");
    assert!(eb.contains(&Event::Duplicate { n: f.n }));
}

#[test]
fn a_frame_that_skips_one_is_reported_as_a_gap_and_its_ops_are_not_delivered() {
    let (mut a, mut b, mut ta, mut tb) = open_pair(&[1], &[1]);
    pump(&mut a, &mut ta); pump(&mut b, &mut tb);
    let _lost = a.send(vec![Op::Unsub { target: Target::Id("lost".into()) }]).unwrap();
    let f = a.send(vec![Op::Unsub { target: Target::Id("after".into()) }]).unwrap();
    ta.send(&f).unwrap();
    let eb = pump(&mut b, &mut tb);
    assert_eq!(eb, vec![Event::Gap { expected: 2 }]);
}

#[test]
fn nothing_can_be_sent_before_the_link_is_open() {
    let mut l = Link::new(me("seat", &[1]));
    assert!(l.send(vec![]).is_err());
    let hello = l.open();
    assert_eq!(hello.n, 1);
    assert!(matches!(&hello.ops[..], [Op::Hello { support, .. }] if support == &vec![1]));
    assert!(l.send(vec![]).is_err(), "still not open: the peer has not answered");
}

#[test]
fn a_bye_from_the_peer_closes_the_link() {
    let (mut a, mut b, mut ta, mut tb) = open_pair(&[1], &[1]);
    pump(&mut a, &mut ta); pump(&mut b, &mut tb);
    let f = a.send(vec![Op::Bye { why: "done".into() }]).unwrap();
    ta.send(&f).unwrap();
    let eb = pump(&mut b, &mut tb);
    assert!(eb.contains(&Event::Closed { why: "done".into() }), "{eb:?}");
    assert!(!b.is_open());
}

#[test]
fn a_frame_in_a_version_not_negotiated_is_refused() {
    let (mut a, mut b, mut ta, mut tb) = open_pair(&[1], &[1]);
    pump(&mut a, &mut ta); pump(&mut b, &mut tb);
    let bad = Frame { v: 7, n: 2, ack: 0, ops: vec![Op::Bye { why: "x".into() }] };
    ta.send(&bad).unwrap();
    let eb = pump(&mut b, &mut tb);
    assert!(matches!(&eb[..], [Event::Refused { .. }]), "{eb:?}");
}

fn hello_frame(n: u64, support: &[u32]) -> Frame {
    Frame { v: 1, n, ack: 0, ops: vec![Op::Hello { ns: "peer".into(), build: "t".into(), epoch: 1.0, have: Default::default(), support: support.to_vec(), token: None, pack: None, seek: None }] }
}

#[test]
fn a_failed_from_the_peer_closes_the_link_and_what_comes_after_is_ignored() {
    let mut l = Link::new(me("seat", &[1]));
    l.open();
    let (ev, reply) = l.receive(Frame { v: 1, n: 1, ack: 1, ops: vec![Op::Failed { support: vec![2], why: "nothing in common".into() }] });
    assert_eq!(ev, vec![Event::Failed { why: "nothing in common".into() }]);
    assert!(reply.is_none(), "a failed is not answered");
    assert!(!l.is_open());
    let (ev, reply) = l.receive(hello_frame(2, &[1]));
    assert!(ev.is_empty() && reply.is_none(), "a closed link ignores everything");
}

#[test]
fn an_op_before_the_peers_hello_is_refused_and_not_delivered() {
    let mut l = Link::new(me("seat", &[1]));
    l.open();
    let (ev, _) = l.receive(Frame { v: 1, n: 1, ack: 1, ops: vec![Op::Unsub { target: Target::Id("e".into()) }] });
    assert!(matches!(&ev[..], [Event::Refused { .. }]), "{ev:?}");
    assert!(!l.is_open());
}

#[test]
fn the_ops_after_a_bye_in_the_same_frame_are_not_delivered() {
    let (mut a, mut b, mut ta, mut tb) = open_pair(&[1], &[1]);
    pump(&mut a, &mut ta); pump(&mut b, &mut tb);
    let f = a.send(vec![
        Op::Unsub { target: Target::Id("one".into()) },
        Op::Bye { why: "enough".into() },
        Op::Unsub { target: Target::Id("two".into()) },
    ]).unwrap();
    ta.send(&f).unwrap();
    let eb = pump(&mut b, &mut tb);
    assert_eq!(eb.len(), 3, "{eb:?}");
    assert!(matches!(&eb[0], Event::Op(Op::Unsub { target: Target::Id(i) }) if i == "one"));
    assert!(matches!(&eb[1], Event::Op(Op::Bye { .. })));
    assert_eq!(eb[2], Event::Closed { why: "enough".into() });
}

#[test]
fn a_hello_that_arrives_before_we_open_opens_the_link_when_we_do() {
    let mut l = Link::new(me("seat", &[1, 2]));
    let (ev, reply) = l.receive(hello_frame(1, &[2]));
    assert!(matches!(&ev[..], [Event::Opened { version: 2, .. }]), "{ev:?}");
    assert!(reply.is_none());
    assert!(!l.is_open(), "our hello is not sent yet");
    let hello = l.open();
    assert_eq!((hello.n, hello.ack), (1, 1), "our first frame acknowledges theirs");
    assert!(l.is_open());
    assert_eq!(l.send(vec![]).unwrap().v, 2, "frames are written in the agreed version");
}

#[test]
fn a_hello_carries_the_token_its_link_was_given_and_the_peer_sees_it() {
    let (mut ta, mut tb) = pipe();
    let (mut a, mut b) = (Link::new(me("kitchen", &[1])).with_token("a.b.c".into()), Link::new(me("seat", &[1])));
    ta.send(&a.open()).unwrap();
    tb.send(&b.open()).unwrap();
    let eb = pump(&mut b, &mut tb);   // what `a` sent
    assert!(matches!(&eb[..], [Event::Opened { peer_ns, peer_token: Some(t), .. }] if peer_ns == "kitchen" && t == "a.b.c"), "{eb:?}");
    let ea = pump(&mut a, &mut ta);   // what `b` sent: no token
    assert!(matches!(&ea[..], [Event::Opened { peer_token: None, .. }]), "a hello with no token shows none: {ea:?}");
}

#[test]
fn a_hello_with_a_token_survives_the_wire_and_a_hello_without_one_has_no_token_field() {
    let with = Frame { v: 1, n: 1, ack: 0, ops: vec![Op::Hello { ns: "k".into(), build: "t".into(), epoch: 1.0, have: Default::default(), support: vec![1], token: Some("x.y.z".into()), pack: None, seek: None }] };
    assert_eq!(Frame::decode(&with.encode()).unwrap(), with);
    let without = Frame { ops: vec![Op::Hello { ns: "k".into(), build: "t".into(), epoch: 1.0, have: Default::default(), support: vec![1], token: None, pack: None, seek: None }], ..with.clone() };
    assert!(without.encode().to_string().find("token").is_none(), "{}", without.encode());
    assert_eq!(Frame::decode(&without.encode()).unwrap(), without);
}

#[test]
fn a_hello_carries_the_seek_its_link_was_given_and_the_peer_sees_it_on_v3() {
    let (mut ta, mut tb) = pipe();
    let (mut a, mut b) = (
        Link::new(me("seat", &[1, 3])).with_seek(Seek { ns: "kitchen".into(), ttl: 8, path: vec![] }),
        Link::new(me("router", &[1, 3])),
    );
    ta.send(&a.open()).unwrap();
    tb.send(&b.open()).unwrap();
    let eb = pump(&mut b, &mut tb);
    assert!(matches!(&eb[..], [Event::Opened { peer_seek: Some(s), version: 3, .. }] if s.ns == "kitchen" && s.ttl == 8), "{eb:?}");
    let ea = pump(&mut a, &mut ta);
    assert!(matches!(&ea[..], [Event::Opened { peer_seek: None, version: 3, .. }]), "the router asks for nothing: {ea:?}");
}

#[test]
fn a_seek_is_ignored_on_a_link_that_did_not_agree_on_v3() {
    let (mut ta, mut tb) = pipe();
    let (mut a, mut b) = (
        Link::new(me("seat", &[1, V3])).with_seek(Seek { ns: "kitchen".into(), ttl: 8, path: vec![] }),
        Link::new(me("router", &[1])),
    );
    ta.send(&a.open()).unwrap();
    tb.send(&b.open()).unwrap();
    let eb = pump(&mut b, &mut tb);
    assert!(matches!(&eb[..], [Event::Opened { peer_seek: None, version: 1, .. }]), "a v1 link ignores seek: {eb:?}");
}

// ---- peer packs in the hello (docs/c1f-layers.md "A peer pack", docs/graph-link.md section 20) -------------------------------------------------------------------------------------

use graphlink_core::frame::PackInfo;

fn pack(name: &str, major: u32, imports: &[(&str, u32)]) -> PackInfo { PackInfo { name: name.into(), major, imports: imports.iter().map(|(n, m)| (n.to_string(), *m)).collect() } }
fn open_packs(a: Option<PackInfo>, b: Option<PackInfo>) -> (Vec<Event>, Vec<Event>) {
    let (mut ta, mut tb) = pipe();
    let (mut la, mut lb) = (Link::new(me("seat", &[2])), Link::new(me("os", &[2])));
    if let Some(p) = a { la = la.with_pack(p); }
    if let Some(p) = b { lb = lb.with_pack(p); }
    ta.send(&la.open()).unwrap();
    tb.send(&lb.open()).unwrap();
    (pump(&mut la, &mut ta), pump(&mut lb, &mut tb))
}

#[test]
fn an_importer_and_an_owner_with_the_same_major_open_and_each_is_told_the_others_pack() {
    let (ea, eb) = open_packs(Some(pack("seat", 1, &[("os", 2)])), Some(pack("os", 2, &[])));
    assert!(matches!(&ea[..], [Event::Opened { peer_pack: Some(p), .. }] if p.name == "os" && p.major == 2), "{ea:?}");
    assert!(matches!(&eb[..], [Event::Opened { peer_pack: Some(p), .. }] if p.name == "seat" && p.imports == vec![("os".to_string(), 2)]), "{eb:?}");
}

#[test]
fn an_importer_of_another_major_is_refused_by_both_sides_before_a_value_moves() {
    let (ea, eb) = open_packs(Some(pack("seat", 1, &[("os", 1)])), Some(pack("os", 2, &[])));
    for (who, e) in [("importer", &ea), ("owner", &eb)] {
        assert!(matches!(&e[..], [Event::Failed { why }] if why.contains("os") && why.contains("major")), "{who}: {e:?}");
    }
}

#[test]
fn a_peer_that_names_no_pack_is_not_checked() {
    let (ea, eb) = open_packs(Some(pack("seat", 1, &[("os", 1)])), None);
    assert!(matches!(&ea[..], [Event::Opened { peer_pack: None, .. }]), "{ea:?}");
    assert!(matches!(&eb[..], [Event::Opened { .. }]), "{eb:?}");
}

#[test]
fn a_hello_with_a_pack_survives_encode_then_decode() {
    let mut l = Link::new(me("seat", &[2])).with_pack(pack("seat", 1, &[("os", 2), ("head", 1)]));
    let f = l.open();
    assert_eq!(Frame::decode(&f.encode()).unwrap(), f);
    assert_eq!(f.encode()["ops"][0]["pack"], serde_json::json!({"name": "seat", "major": 1, "imports": [["os", 2], ["head", 1]]}));
}
