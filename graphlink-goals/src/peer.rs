//! The GraphLink side: this program as a peer of the seat over the shared-memory regions the seat made (docs/store-bridge.md; copied from graphlink-claude's src/peer.rs, which was copied from membrama's: it
//! should move into a shared crate and be used by all of them). The seat makes the control rings `/gl-<name>-ctl` and its cell table `/gl-<name>-sc` and sends its hello first; the peer attaches both, answers, and makes
//! its own cell table `/gl-<name>-pc` (it is the only writer; the seat maps it read-only). Sans-I/O: `poll` is called by whoever owns the thread; nothing here blocks or starts a thread.
//! Unlike the claude peer this one reads nothing of the seat's table and writes only what changed (`publish` skips a value it already shows, so an unchanged cell keeps its revision).
use graphlink_core::frame::{Op, V2, VERSION};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_shm::cells::{CellState, Cells, CellsReader, Reclaim};
use graphlink_shm::v2::{Side, V2Params};
use graphlink_shm::Shm;
use serde_json::Value as J;
use std::collections::{HashMap, HashSet};

/// The owner's numbers for the regions (the `peers` fact declares the same ones to the seat).
#[derive(Clone, Debug, PartialEq)]
pub struct Numbers { pub slots: u64, pub key_cap: u32, pub val_cap: u32, pub epoch: u64, pub spins: u64, pub depth: usize }

pub struct Peer {
    ctl: Shm,
    link: Link,
    own: Cells,
    /// the seat's cell table: v1 links use it (reclamation); a peer that can speak v2 attaches it only if the seat made it
    seat: Option<CellsReader>,
    /// the v2 numbers, when this peer may speak v2 (the four options of the command line)
    params: Option<V2Params>,
    /// the v2 side, once the link has agreed version 2
    side: Option<Side>,
    revs: HashMap<String, f64>,
    shown: HashMap<String, J>,
    nodes: HashSet<String>,
    reclaim: Reclaim,
    hello_sent: bool,
    spins: u64,
    depth: usize,
}

fn cell_key(eid: &str, prop: &str) -> String { format!("{eid}\u{1}{prop}") }

impl Peer {
    /// The token the seat made for this peer; it goes in the hello (the seat refuses a hello without one). The token names no grants, so the seat does not forward a write of its own to this peer's nodes.
    pub fn with_token(mut self, token: String) -> Peer { self.link = self.link.with_token(token); self }

    pub fn attach(name: &str, ns: &str, n: &Numbers) -> Result<Peer, String> { Peer::attach_with(name, ns, n, None) }

    /// `v2`: the owner's four numbers for protocol v2 (docs/events-v2.md). With them this peer lists version 2 in its hello and, on a link that agrees it, publishes events (the seat's cell table is
    /// then optional); without them it speaks version 1 only, as before.
    pub fn attach_with(name: &str, ns: &str, n: &Numbers, v2: Option<V2Params>) -> Result<Peer, String> {
        let ctl = Shm::attach(format!("/gl-{name}-ctl"))?;
        let _ = graphlink_shm::remove_region(&format!("/gl-{name}-pc"));   // an old table of a peer that died
        let own = Cells::create(format!("/gl-{name}-pc"), n.slots, n.key_cap, n.val_cap, n.epoch)?;
        let seat = if v2.is_some() { CellsReader::attach(format!("/gl-{name}-sc")).ok() } else { Some(CellsReader::attach(format!("/gl-{name}-sc"))?) };
        let mut link = Link::new(Me { ns: ns.into(), build: format!("graphlink-goals {}", env!("CARGO_PKG_VERSION")), epoch: n.epoch as f64, support: vec![VERSION], initiator: false });
        if v2.is_some() { link.offer(vec![VERSION, V2]); }
        Ok(Peer { ctl, link, own, seat, params: v2, side: None, revs: HashMap::new(), shown: HashMap::new(), nodes: HashSet::new(), reclaim: Reclaim::new(), hello_sent: false, spins: n.spins, depth: n.depth })
    }

    /// Takes the frames that arrived, answers what the link answers, and returns the events. Writes the seat forwards are NOT refused here: the bridge decides (a write to `Shell:...` runs it; anything else is refused by the bridge, this reading is live).
    pub fn poll(&mut self) -> Result<Vec<Event>, String> {
        let mut events = Vec::new();
        while let Some(frame) = self.ctl.recv().map_err(|e| format!("the control rings: {e:?}"))? {
            let (evs, reply) = self.link.receive(frame);
            if let Some(r) = reply { self.ctl.send(&r).map_err(|e| format!("the control rings: {e:?}"))?; }
            events.extend(evs);
        }
        if !self.hello_sent && events.iter().any(|e| matches!(e, Event::Opened { .. })) {
            let hello = self.link.open();
            self.ctl.send(&hello).map_err(|e| format!("the control rings: {e:?}"))?;
            self.hello_sent = true;
        }
        if let Some(p) = self.params {
            if self.side.is_none() && events.iter().any(|e| matches!(e, Event::Opened { version, .. } if *version >= V2)) { self.side = Some(Side::new(p, self.ctl.frame_limit(), V2, 0.0)); }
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

    /// The verdict of a write the seat forwarded (the bridge ran it, or refused it): the receipt goes back to the writer in the same turn.
    pub fn reply(&mut self, wid: &str, refused: Option<String>) -> Result<(), String> {
        if !self.link.is_open() { return Ok(()); }
        let frame = self.link.send(vec![Op::Res { wid: wid.to_string(), refused }])?;
        self.ctl.send(&frame).map_err(|e| format!("the control rings: {e:?}"))
    }

    pub fn is_open(&self) -> bool { self.link.is_open() }
    /// Whether the seat's end of the control rings has been dropped (the seat stopped): the peer should end.
    pub fn is_closed(&self) -> bool { self.ctl.is_closed() }
    /// The latest value of a cell the seat published, or `None` when it is not there (the seat's replica).
    pub fn read(&self, eid: &str, prop: &str) -> Result<Option<J>, String> {
        if let Some(side) = &self.side { return Ok(side.read(eid, prop)); }
        Ok(self.seat.as_ref().ok_or_else(|| "the seat made no cell table for this link".to_string())?.get(&cell_key(eid, prop), self.spins, self.depth)?.filter(|c| c.state == CellState::Live).map(|c| c.value))
    }

    /// Send ops on the link (v1): the answer to a one-shot read, or any other frame this peer owes the seat.
    pub fn send_ops(&mut self, ops: Vec<Op>) -> Result<(), String> {
        if ops.is_empty() { return Ok(()); }
        let f = self.link.send(ops)?;
        self.ctl.send(&f).map_err(|e| format!("the control rings: {e:?}"))
    }

    /// Writes one cell of this peer's table when its value is not the one already shown. The first cell of a node also makes the node's own cell (the node's id and an empty prop), which the seat's driver reads first.
    /// On an error nothing is recorded as shown, so the next turn tries again.
    pub fn publish(&mut self, eid: &str, prop: &str, value: &J) -> Result<(), String> {
        if let Some(side) = self.side.as_mut() { side.publish(eid, prop, value); return Ok(()); }
        if self.params.is_some() && !self.link.is_open() { return Err("the link is not open yet (version 1 or 2 is not agreed)".into()); }
        let key = cell_key(eid, prop);
        if self.shown.get(&key) == Some(value) { return Ok(()); }
        if !self.nodes.contains(eid) {
            self.put_cell(&cell_key(eid, ""), &J::Bool(true))?;
            self.nodes.insert(eid.to_string());
        }
        self.put_cell(&key, value)?;
        self.shown.insert(key, value.clone());
        Ok(())
    }

    fn put_cell(&mut self, key: &str, value: &J) -> Result<(), String> {
        let rev = self.revs.get(key).copied().unwrap_or(0.0) + 1.0;
        self.own.put(key, rev, value)?;
        self.revs.insert(key.to_string(), rev);
        Ok(())
    }

    /// A node this peer owns goes away: the node's own cell and every cell of it become Gone, and their slots can be reused once the seat has acknowledged.
    pub fn retire(&mut self, eid: &str) -> Result<(), String> {
        if let Some(side) = self.side.as_mut() { side.retire(eid); return Ok(()); }
        if !self.nodes.contains(eid) { return Ok(()); }
        let prefix = cell_key(eid, "");
        let mut keys: Vec<String> = self.revs.keys().filter(|k| k.starts_with(&prefix)).cloned().collect();
        keys.sort();
        for k in keys {
            let rev = self.revs[&k] + 1.0;
            self.own.mark(&k, rev, CellState::Gone, "")?;
            self.revs.insert(k.clone(), rev);
            self.shown.remove(&k);
        }
        self.nodes.remove(eid);
        Ok(())
    }

    /// The ids of the nodes this peer shows now.
    pub fn nodes(&self) -> Vec<String> { if let Some(side) = &self.side { return side.nodes(); } let mut v: Vec<String> = self.nodes.iter().cloned().collect(); v.sort(); v }

    /// Before the turn: the count of the seat's removals, to acknowledge after it.
    pub fn before(&self) -> u64 { self.seat.as_ref().map(Reclaim::before).unwrap_or(0) }
    /// After the turn: say that the seat's removals up to `seen` have been seen, and reuse the slots of this table the seat has acknowledged.
    pub fn after(&mut self, seen: u64) -> Result<(), String> { if let Some(side) = self.side.as_mut() { return side.drive_now(&mut self.ctl, &mut self.link, false); } match self.seat.as_ref() { Some(seat) => self.reclaim.after(seen, seat, &mut self.own, self.spins, self.depth), None => Ok(()) } }
}
