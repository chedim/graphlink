//! The GraphLink side: this program as a peer of the seat over the shared-memory regions the seat made (docs/openai-peer.md; copied from graphlink-claude, which copied it from membrama's src/peer.rs, the minimum this peer uses: it should move into a shared crate).
//! The seat makes the control rings `/gl-<name>-ctl` and its cell table `/gl-<name>-sc` and sends its hello first; the peer attaches both, answers,
//! makes its own cell table `/gl-<name>-pc` (it is the only writer; the seat maps it read-only) and reads the seat's cells it subscribed to.
//! Sans-I/O like the library: `poll` is called by whoever owns the thread; nothing here blocks or starts a thread.
use graphlink_core::frame::{Op, Target, V2, VERSION};
use graphlink_core::pack::{parse_header, Header};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_shm::cells::{CellState, Cells, CellsReader, Reclaim};
use graphlink_shm::v2::{Side, V2Params};
use graphlink_shm::Shm;
use serde_json::Value as J;

/// What a cell of the seat's table says: its value, that it is not there (yet, or gone), or that the seat's table could not store the value and why (a `Refused` cell).
#[derive(Clone, Debug, PartialEq)]
pub enum Seen { Live(J), Absent, Refused(String) }

/// The owner's numbers for the regions (the `peers` fact declares the same ones to the seat).
#[derive(Clone, Debug, PartialEq)]
pub struct Numbers { pub slots: u64, pub key_cap: u32, pub val_cap: u32, pub epoch: u64, pub spins: u64, pub depth: usize }

pub struct Peer {
    /// this peer\'s pack: what it exports
    pack: Header,
    ctl: Shm,
    link: Link,
    own: Cells,
    /// the seat's cell table: v1 links read it; a peer that can speak v2 attaches it only if the seat made it
    seat: Option<CellsReader>,
    /// the v2 numbers, when this peer may speak v2 (the four options of the command line)
    params: Option<V2Params>,
    /// the v2 side, once the link has agreed version 2
    side: Option<Side>,
    reclaim: Reclaim,
    hello_sent: bool,
    spins: u64,
    depth: usize,
    val_cap: u32,
}

/// A cell's key: the node id, U+0001, the prop (`docs/graph-link.md`).
fn cell_key(eid: &str, prop: &str) -> String { format!("{eid}\u{1}{prop}") }

/// The pack this peer ships with (`pack/react.c1f`).
const PACK: &str = include_str!("../pack/react.c1f");

impl Peer {
    /// The token the seat made for this peer; it goes in the hello (the seat refuses a hello without one).
    pub fn with_token(mut self, token: String) -> Peer { self.link = self.link.with_token(token); self }

    /// `name` is the peer's name in the seat's `peers` fact (the regions are `/gl-<name>-ctl`, `-sc`, `-pc`); `ns` is the namespace it owns.
    pub fn attach(name: &str, ns: &str, n: &Numbers) -> Result<Peer, String> { Peer::attach_with(name, ns, n, None) }

    /// `v2`: the owner's four numbers for protocol v2 (docs/events-v2.md). With them this peer lists version 2 in its hello and, on a link that agrees it, publishes events and reads a replica
    /// (the seat's cell table is then optional); without them it speaks version 1 only, as before.
    pub fn attach_with(name: &str, ns: &str, n: &Numbers, v2: Option<V2Params>) -> Result<Peer, String> {
        let ctl = Shm::attach(format!("/gl-{name}-ctl"))?;
        let _ = graphlink_shm::remove_region(&format!("/gl-{name}-pc"));   // an old table of a peer that died
        let own = Cells::create(format!("/gl-{name}-pc"), n.slots, n.key_cap, n.val_cap, n.epoch)?;
        let seat = if v2.is_some() { CellsReader::attach(format!("/gl-{name}-sc")).ok() } else { Some(CellsReader::attach(format!("/gl-{name}-sc"))?) };
        let pack = parse_header(PACK).expect("the pack shipped with this peer");
        let mut link = Link::new(Me { ns: ns.into(), build: format!("graphlink-react {}", env!("CARGO_PKG_VERSION")), epoch: n.epoch as f64, support: vec![VERSION], initiator: false }).with_pack(pack.info());
        if v2.is_some() { link.offer(vec![VERSION, V2]); }
        Ok(Peer { ctl, link, pack, own, seat, params: v2, side: None, reclaim: Reclaim::new(), hello_sent: false, spins: n.spins, depth: n.depth, val_cap: n.val_cap })
    }

    /// Takes the frames that arrived, answers what the link answers, and returns the events (ops from the seat among them).
    pub fn poll(&mut self) -> Result<Vec<Event>, String> {
        let mut events = Vec::new();
        while let Some(frame) = self.ctl.recv().map_err(|e| format!("the control rings: {e:?}"))? {
            let (evs, reply) = self.link.receive(frame);
            if let Some(r) = reply { self.ctl.send(&r).map_err(|e| format!("the control rings: {e:?}"))?; }
            events.extend(evs);
        }
        // the seat spoke first; the link does not answer a hello by itself, so the peer sends its own once it has seen the seat's
        if !self.hello_sent && events.iter().any(|e| matches!(e, Event::Opened { .. })) {
            let hello = self.link.open();
            self.ctl.send(&hello).map_err(|e| format!("the control rings: {e:?}"))?;
            self.hello_sent = true;
        }
        if let Some(p) = self.params {
            if self.side.is_none() && events.iter().any(|e| matches!(e, Event::Opened { version, .. } if *version >= V2)) { self.side = Some(Side::new(p, self.ctl.frame_limit(), V2, 0.0, self.pack.clone())); }
            if let Some(side) = self.side.as_mut() {
                for e in &events { if let Event::Op(op) = e { side.on_op(op); } }
                side.drive_now(&mut self.ctl, &mut self.link, !events.is_empty())?;
            }
        }
        Ok(events)
    }

    /// The version the link agreed (1 until the seat's hello is taken).
    pub fn version(&self) -> u32 { self.link.version() }

    /// Whether this link runs protocol v2 (events, no cells).
    pub fn speaks_v2(&self) -> bool { self.side.is_some() }

    pub fn is_open(&self) -> bool { self.link.is_open() }

    /// Whether the seat's end of the control rings has been dropped (the seat stopped): the peer should end.
    pub fn is_closed(&self) -> bool { self.ctl.is_closed() }

    /// Before reading the seat's table in a turn: the count of the seat's removals, to acknowledge after the pass.
    pub fn before(&self) -> u64 { self.seat.as_ref().map(Reclaim::before).unwrap_or(0) }

    /// On a v2 link it also sends what this turn changed (so a change made during the turn does not wait for the next poll). After the pass: say that the seat's removals up to `seen` have been seen, and reuse the slots of this table the seat has acknowledged. An acknowledgement that cannot be written
    /// (this table has no slot left for it) is an error and is tried again next turn.
    pub fn after(&mut self, seen: u64) -> Result<(), String> { if let Some(side) = self.side.as_mut() { return side.drive_now(&mut self.ctl, &mut self.link, false); } match self.seat.as_ref() { Some(seat) => self.reclaim.after(seen, seat, &mut self.own, self.spins, self.depth), None => Ok(()) } }

    /// On a v1 link: asks the seat to publish a node (or a prefix) of its own to `/gl-<name>-sc`. On a v2 link it does nothing.
    pub fn subscribe(&mut self, target: Target, props: Option<Vec<String>>) -> Result<(), String> {
        if self.side.is_some() { return Ok(()); }   // a v2 link has nothing to subscribe to: the seat pushes what it exports (docs/events-v2.md, 2b)
        let frame = self.link.send(vec![Op::Sub { target, props, limit: None }])?;
        self.ctl.send(&frame).map_err(|e| format!("the control rings: {e:?}"))
    }

    /// Sends ops to the seat: the mind asks for the AUTHORED feed with `Op::Changes` and applies its block through the peer clifflet runner with `Op::Wr`.
    pub fn send(&mut self, ops: Vec<Op>) -> Result<(), String> {
        let frame = self.link.send(ops)?;
        self.ctl.send(&frame).map_err(|e| format!("the control rings: {e:?}"))
    }

    /// The latest value of a cell the seat published, or `None` when it is not there (or is gone or refused).
    pub fn read(&self, eid: &str, prop: &str) -> Result<Option<J>, String> {
        if let Some(side) = &self.side { return Ok(side.read(eid, prop)); }
        Ok(self.seat()?.get(&cell_key(eid, prop), self.spins, self.depth)?.filter(|c| c.state == CellState::Live).map(|c| c.value))
    }

    /// What the seat's cell says, with a refusal told apart from absence: a value that did not fit the seat's table is a `Refused` cell, and waiting for it would be waiting for ever.
    pub fn seen(&self, eid: &str, prop: &str) -> Result<Seen, String> {
        if let Some(side) = &self.side { return Ok(match (side.read(eid, prop), side.refused(eid)) { (Some(v), _) => Seen::Live(v), (None, Some(why)) => Seen::Refused(why), _ => Seen::Absent }); }
        Ok(match self.seat()?.get(&cell_key(eid, prop), self.spins, self.depth)? {
            Some(c) if c.state == CellState::Live => Seen::Live(c.value),
            Some(c) if c.state == CellState::Refused => Seen::Refused(c.value.as_str().unwrap_or("refused").to_string()),
            _ => Seen::Absent,
        })
    }

    fn seat(&self) -> Result<&CellsReader, String> { self.seat.as_ref().ok_or_else(|| "the seat made no cell table for this link".to_string()) }

    /// The most bytes a cell's value can take (the CBOR item as a whole, its header included).
    pub fn val_cap(&self) -> u32 { self.val_cap }

    /// The live cells of the seat's table whose node id starts with `prefix`: `(node id, prop, value)`.
    pub fn scan(&self, prefix: &str) -> Result<Vec<(String, String, J)>, String> {
        if let Some(side) = &self.side { return Ok(side.scan(prefix)); }
        let mut out = Vec::new();
        for (key, cell) in self.seat()?.scan(prefix, self.spins, self.depth)? {
            if cell.state != CellState::Live { continue; }
            if let Some((eid, prop)) = key.split_once('\u{1}') { out.push((eid.to_string(), prop.to_string(), cell.value)); }
        }
        Ok(out)
    }
}
