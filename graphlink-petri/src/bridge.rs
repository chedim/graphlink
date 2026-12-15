//! The turn of the bridge: the seat's chat messages (its `Vm:<ns>.unprocessed` signal, as the reactor takes them) arrive in the dish whole, the dish steps, and the peer says what it made as cells. The ONE thing written TO this peer is a funclet:
//! `<ns>::Dish:main.funclet = {id, patterns, guard?, lines, copies?}` (the model or the operator writes it; the data being interpreted is never written by the model: the seat's chat feeds it).
//! Published: `<ns>::Recall:main.text` (what the funclets made of the messages: the reactor adds it to its window), `<ns>::Dish:main` (counts), `<ns>::Funclet:<id>` (`copies`, `lines`) and `<ns>::Pick:<n>`
//! (the last picks with their candidates and their draw: the dice are replayable from the seed and the arrivals).
use crate::feed::{arrival_from_signal, funclet_from, recall_text, recall_write};
use crate::peer::Peer;
use crate::{Dish, PICK_LOG};
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use serde_json::{json, Value as J};
use std::collections::{HashMap, HashSet};

pub struct Bridge {
    pub peer: Peer,
    ns: String,
    dish: Dish,
    seen: HashSet<String>,
    subscribed: bool,
    /// the last signal consumed (acked, so the seat stops re-sending it)
    acked: f64,
    /// the recall as last written to the seat (a write is made only when it moved), and the writes made
    sent_recall: Option<String>,
    writes: u64,
    recall_lines: usize,
    /// the value last published per (eid, prop): a cell is rewritten only when its value moved
    shown: HashMap<String, J>,
    published: HashSet<String>,
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, seed: u64, recall_lines: usize) -> Bridge {
        Bridge { peer, ns: ns.into(), dish: Dish::new(seed), seen: HashSet::new(), subscribed: false, acked: 0.0, sent_recall: None, writes: 0, recall_lines, shown: HashMap::new(), published: HashSet::new() }
    }
    fn dish_eid(&self) -> String { format!("{}::Dish:main", self.ns) }

    pub fn tick(&mut self) -> Result<(), String> {
        let seen_before = self.peer.before();
        let events = self.peer.poll()?;
        if !self.peer.is_open() { return Ok(()); }
        // a (re)opened link is a fresh subscription
        if events.iter().any(|e| matches!(e, Event::Opened { .. })) { self.subscribed = false; self.shown.clear(); self.published.clear(); self.sent_recall = None; }
        if !self.subscribed {
            self.acked = 0.0;
            self.peer.send(vec![Op::Signals { since: 0.0 }])?;   // from 0: the seat replays its retained unacked signals (at-least-once)
            self.subscribed = true;
        }
        let mut top = self.acked;
        for e in &events {
            if let Event::Op(Op::Signal { seq, eid, prop, value, .. }) = e {
                if *seq > top { top = *seq; }
                if let Some((id, props)) = arrival_from_signal(eid, prop, value, &self.ns, &mut self.seen) { self.dish.add_object(&id, props); }
            }
            if let Event::Op(Op::Wr { wid, id, prop, value }) = e {
                let refused = if *id == self.dish_eid() && prop == "funclet" {
                    funclet_from(value).and_then(|f| self.dish.try_add_funclet(f)).err()
                } else { Some(format!("{id}.{prop} is read-only: write {} .funclet to add a funclet", self.dish_eid())) };
                self.peer.reply(wid, refused)?;
            }
        }
        if top > self.acked { self.acked = top; self.peer.send(vec![Op::Ack { seq: top }])?; }
        for r in self.dish.step() { if let Some(why) = r.error { eprintln!("graphlink-petri: funclet {} on {}: {why}", r.funclet, r.object); } }
        self.publish();
        if let Err(e) = self.peer.after(seen_before) { eprintln!("graphlink-petri: reclaiming slots: {e}"); }
        Ok(())
    }

    fn put(&mut self, eid: &str, prop: &str, v: J) {
        let key = format!("{eid}\u{1}{prop}");
        if self.shown.get(&key) == Some(&v) { return; }
        match self.peer.publish(eid, prop, &v) { Ok(()) => { self.shown.insert(key, v); self.published.insert(eid.to_string()); } Err(e) => eprintln!("graphlink-petri: cannot publish {eid}.{prop} yet: {e}") }
    }

    fn publish(&mut self) {
        let recall = recall_text(&self.dish, self.recall_lines);
        if self.sent_recall.as_deref() != Some(recall.as_str()) {
            self.writes += 1;
            match self.peer.send(vec![recall_write(&recall, self.writes)]) { Ok(()) => self.sent_recall = Some(recall.clone()), Err(e) => eprintln!("graphlink-petri: cannot write the recall to the seat yet: {e}") }
        }
        self.put(&format!("{}::Recall:main", self.ns), "text", json!(recall));
        let counts = json!({"objects": self.dish.objects().len(), "funclets": self.dish.funclets().len(), "picks": self.dish.pick_count()});
        let eid = self.dish_eid();
        self.put(&eid, "state", counts);
        let mut live: HashSet<String> = [format!("{}::Recall:main", self.ns), eid].into_iter().collect();
        for f in self.dish.funclets().to_vec() {
            let e = format!("{}::Funclet:{}", self.ns, f.id);
            self.put(&e, "copies", json!(f.copies));
            self.put(&e, "lines", json!(f.lines));
            live.insert(e);
        }
        for p in self.dish.picks().to_vec().iter().rev().take(PICK_LOG.min(20)) {
            let e = format!("{}::Pick:{}", self.ns, p.n);
            self.put(&e, "pick", json!({"object": p.object, "candidates": p.candidates, "draw": p.draw, "chosen": p.chosen}));
            live.insert(e);
        }
        for gone in self.published.iter().filter(|e| !live.contains(*e)).cloned().collect::<Vec<_>>() {
            if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-petri: cannot retire {gone}: {e}"); }
            self.published.remove(&gone);
            self.shown.retain(|k, _| !k.starts_with(&format!("{gone}\u{1}")));
        }
    }
}
