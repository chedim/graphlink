//! The state machine of one link to one peer (docs/frames.md, "A link"): the hello and the version negotiation, the frame counters, and what a frame taken from the peer
//! means to the engine. Sans-I/O: `receive` takes a frame and returns events (and maybe a frame to send back); `open` and `send` return the frames to give a transport.
use std::collections::BTreeMap;

use crate::frame::{negotiate, Frame, Negotiated, Op, PackInfo, Proposal, Seek, VERSION};
use crate::order::{Inbox, Outbox, Take};

/// What this side says about itself in its `hello`.
#[derive(Clone, Debug)]
/// `initiator`: this side opened the connection (or made the control region): its upgrade proposal wins when both peers propose at once.
pub struct Me { pub ns: String, pub build: String, pub epoch: f64, pub support: Vec<u32>, pub initiator: bool }

/// What `receive` tells the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// the peer's hello was taken and a version is agreed
    Opened { peer_ns: String, peer_build: String, peer_epoch: f64, have: BTreeMap<String, f64>, version: u32, peer_token: Option<String>, peer_seek: Option<Seek>, peer_pack: Option<PackInfo> },
    /// an op from the peer, in order, once
    Op(Op),
    /// a frame already taken was dropped
    Duplicate { n: u64 },
    /// a frame skipped one; it was not taken, and `expected` is the `n` that should have come
    Gap { expected: u64 },
    /// no version in common (we sent `failed`), or the peer says it has none; the link is closed
    Failed { why: String },
    /// the peer said `bye`; the link is closed
    Closed { why: String },
    /// the peer proposes moving the link; answer with `accept_upgrade` or `refuse_upgrade`
    UpgradeProposed(Proposal),
    /// the peer accepted our proposal: switch to it (the counters go on)
    Upgraded(Proposal),
    /// the peer refused our proposal: the transport we had is still the one
    UpgradeRefused { why: String },
    /// the frame broke a rule (an op before the hello, a version that was not negotiated); it was not delivered
    Refused { why: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State { Idle, Opening, Open, Closed }

#[derive(Clone, Debug, PartialEq)]
enum Upgrade { None, Proposed(Proposal), Incoming(Proposal) }

pub struct Link { token: Option<String>, seek: Option<Seek>, pack: Option<PackInfo>, me: Me, state: State, version: u32, hello_seen: bool, inbox: Inbox, outbox: Outbox, received_nonempty: u64, upgrade: Upgrade }

impl Link {
    pub fn new(me: Me) -> Link { Link { token: None, seek: None, pack: None, me, state: State::Idle, version: VERSION, hello_seen: false, inbox: Inbox::default(), outbox: Outbox::default(), received_nonempty: 0, upgrade: Upgrade::None } }

    /// The credential this side puts in its `hello` (a JWT string); the receiving side checks it, the link only carries it.
    pub fn with_token(mut self, token: String) -> Link { self.token = Some(token); self }

    /// The namespace this side wants the link to reach (protocol v3): a router fronts it and forwards. The link only carries it.
    pub fn with_seek(mut self, seek: Seek) -> Link { self.seek = Some(seek); self }

    /// The peer pack this side says in its `hello` (its name and major version, and the packs it imports): a peer whose imports name this side's pack at another major is refused.
    pub fn with_pack(mut self, pack: PackInfo) -> Link { self.pack = Some(pack); self }

    /// The versions this side speaks (what its `hello` lists): a peer that runs v2 adds 2 before it opens the link.
    pub fn offer(&mut self, support: Vec<u32>) { self.me.support = support; }

    pub fn is_open(&self) -> bool { self.state == State::Open }

    fn highest(&self) -> u32 { self.me.support.iter().copied().max().unwrap_or(VERSION) }

    /// The first frame: our `hello`, written in the highest version we speak (a hello is decodable in every version).
    pub fn open(&mut self) -> Frame {
        let hello = Op::Hello { ns: self.me.ns.clone(), build: self.me.build.clone(), epoch: self.me.epoch, have: BTreeMap::new(), support: self.me.support.clone(), token: self.token.clone(), seek: self.seek.clone(), pack: self.pack.clone() };
        if self.state == State::Idle { self.state = if self.hello_seen { State::Open } else { State::Opening }; }
        self.outbox.frame(self.highest(), &self.inbox, vec![hello])
    }

    /// A frame for the peer; only once the link is open (our hello sent and theirs taken).
    pub fn send(&mut self, ops: Vec<Op>) -> Result<Frame, String> {
        if self.state != State::Open { return Err("the link is not open".into()); }
        if matches!(self.upgrade, Upgrade::Proposed(_)) { return Err("an upgrade is pending: hold frames until the peer answers it".into()); }
        Ok(self.outbox.frame(self.version, &self.inbox, ops))
    }

    /// The version this link speaks (the highest both sides listed).
    pub fn version(&self) -> u32 { self.version }

    /// Frames sent and not yet acknowledged by the peer.
    pub fn unacked(&self) -> u64 { self.outbox.unacked() }

    pub fn ack_due(&self) -> bool { self.received_nonempty > self.outbox.carried_ack() }

    pub fn outstanding(&self) -> u64 { self.outbox.outstanding() }

    pub fn acked_nonempty(&self) -> u64 { self.outbox.acked_nonempty() }

    /// The highest of our frames the peer has acknowledged.
    pub fn peer_acked(&self) -> u64 { self.outbox.acked_n() }

    /// A frame with no ops: it carries only the `ack` of what this side has taken (a reader that has nothing to say still says it took the frames).
    pub fn ack_frame(&mut self) -> Result<Frame, String> { self.send(vec![]) }

    /// Say `bye` and close this side of the link (`why` is text the peer shows, e.g. `overloaded`).
    pub fn bye(&mut self, why: &str) -> Frame {
        self.state = State::Closed;
        self.outbox.frame(self.version, &self.inbox, vec![Op::Bye { why: why.to_string() }])
    }

    /// Propose moving the link to another transport or encoding. Until the peer answers, `send` is an error (the caller holds its frames); on `Event::Upgraded` it switches.
    pub fn propose(&mut self, p: Proposal) -> Result<Frame, String> {
        if self.state != State::Open { return Err("the link is not open".into()); }
        if self.upgrade != Upgrade::None { return Err("an upgrade is already pending".into()); }
        self.upgrade = Upgrade::Proposed(p.clone());
        Ok(self.outbox.frame(self.version, &self.inbox, vec![Op::Upgrade(p)]))
    }

    /// Accept what the peer proposed (after `Event::UpgradeProposed`): the frame to send, and then the caller switches.
    pub fn accept_upgrade(&mut self) -> Result<Frame, String> {
        match std::mem::replace(&mut self.upgrade, Upgrade::None) {
            Upgrade::Incoming(p) => Ok(self.outbox.frame(self.version, &self.inbox, vec![Op::Upgraded(p)])),
            other => { self.upgrade = other; Err("the peer has proposed no upgrade".into()) }
        }
    }

    /// Refuse what the peer proposed.
    pub fn refuse_upgrade(&mut self, why: &str) -> Result<Frame, String> {
        match std::mem::replace(&mut self.upgrade, Upgrade::None) {
            Upgrade::Incoming(_) => Ok(self.outbox.frame(self.version, &self.inbox, vec![Op::UpgradeRefused { why: why.to_string() }])),
            other => { self.upgrade = other; Err("the peer has proposed no upgrade".into()) }
        }
    }

    /// Take a frame from the peer: the events for the engine, and a frame to send straight back (the `failed` of a version mismatch).
    pub fn receive(&mut self, frame: Frame) -> (Vec<Event>, Option<Frame>) {
        if self.state == State::Closed { return (vec![], None); }
        match self.inbox.take(frame.n) {
            Take::Duplicate => return (vec![Event::Duplicate { n: frame.n }], None),
            Take::Gap { expected } => return (vec![Event::Gap { expected }], None),
            Take::Accept => {}
        }
        self.outbox.acked(frame.ack);
        if !frame.ops.is_empty() { self.received_nonempty = frame.n; }
        let mut events = vec![];
        let mut reply = None;
        for op in frame.ops {
            match op {
                Op::Hello { ns, build, epoch, have, support, token, seek, pack } => match negotiate(&self.me.support, &support) {
                    Negotiated::Speak(_) if pack_conflict(self.pack.as_ref(), pack.as_ref()).is_some() => {
                        let why = pack_conflict(self.pack.as_ref(), pack.as_ref()).unwrap_or_default();
                        let failed = Op::Failed { support: self.me.support.clone(), why: why.clone() };
                        self.state = State::Closed;
                        events.push(Event::Failed { why });
                        reply = Some(self.outbox.frame(self.highest(), &self.inbox, vec![failed]));
                        break;
                    }
                    Negotiated::Speak(version) => {
                        self.version = version;
                        self.hello_seen = true;
                        if self.state == State::Opening { self.state = State::Open; }
                        // `seek` is only meaningful on a link that agreed protocol 3; an older link ignores it
                        let peer_seek = if version >= crate::frame::V3 { seek } else { None };
                        events.push(Event::Opened { peer_ns: ns, peer_build: build, peer_epoch: epoch, have, version, peer_token: token, peer_seek, peer_pack: pack });
                    }
                    Negotiated::Failed(failed) => {
                        self.state = State::Closed;
                        if let Op::Failed { why, .. } = &failed { events.push(Event::Failed { why: why.clone() }); }
                        reply = Some(self.outbox.frame(self.highest(), &self.inbox, vec![failed]));
                        break;
                    }
                },
                Op::Failed { why, .. } => { self.state = State::Closed; events.push(Event::Failed { why }); break; }
                Op::Unknown(_) => {}
                _ if !self.hello_seen => { events.push(Event::Refused { why: "an op before the peer's hello".into() }); break; }
                _ if self.state == State::Open && frame.v != self.version => { events.push(Event::Refused { why: format!("a frame in version {}, the link speaks {}", frame.v, self.version) }); break; }
                Op::Upgrade(p) => match &self.upgrade {
                    _ if self.state != State::Open => { events.push(Event::Refused { why: "an upgrade before the link is open".into() }); break; }
                    Upgrade::None => { self.upgrade = Upgrade::Incoming(p.clone()); events.push(Event::UpgradeProposed(p)); }
                    // both proposed at once: the initiator's stands; the other gives up its own and is asked to answer the initiator's
                    Upgrade::Proposed(_) if self.me.initiator => {}
                    Upgrade::Proposed(_) => { self.upgrade = Upgrade::Incoming(p.clone()); events.push(Event::UpgradeProposed(p)); }
                    Upgrade::Incoming(_) => { events.push(Event::Refused { why: "an upgrade while another is pending".into() }); break; }
                },
                Op::Upgraded(p) => match &self.upgrade {
                    Upgrade::Proposed(q) if *q == p => { self.upgrade = Upgrade::None; events.push(Event::Upgraded(p)); }
                    _ => { events.push(Event::Refused { why: "an upgraded nobody asked for".into() }); break; }
                },
                Op::UpgradeRefused { why } => match &self.upgrade {
                    Upgrade::Proposed(_) => { self.upgrade = Upgrade::None; events.push(Event::UpgradeRefused { why }); }
                    _ => { events.push(Event::Refused { why: "an upgrade_refused nobody asked for".into() }); break; }
                },
                Op::Bye { why } => { events.push(Event::Op(Op::Bye { why: why.clone() })); events.push(Event::Closed { why }); self.state = State::Closed; break; }
                other => events.push(Event::Op(other)),
            }
        }
        (events, reply)
    }
}

/// Two peers whose packs depend on each other must agree on the major version: the importer's `imports` name the owner's pack at one major, the owner's pack has another (either way round).
fn pack_conflict(mine: Option<&PackInfo>, theirs: Option<&PackInfo>) -> Option<String> {
    let (me, them) = (mine?, theirs?);
    let one_way = |importer: &PackInfo, owner: &PackInfo| importer.imports.iter().find(|(n, m)| *n == owner.name && *m != owner.major)
        .map(|(n, m)| format!("pack {n}: imported at major {m}, the owner's is major {}", owner.major));
    one_way(them, me).or_else(|| one_way(me, them))
}
