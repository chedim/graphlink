# Protocol v2: events only

Status: the core coalescer and replica and configured v2 peers are built in this tree; the seat and bridge migration remains incomplete. This page records the design as well as the implementation status below. v1 (the cell table of `docs/shared-memory.md`, sections 2 to 4c) continues to work.

## 1. Why

Between a seat and a local peer, shared state lives in a **cell table**: one slot per `(eid, prop)`, a fixed number of slots chosen when the peer is declared (`slots`, `key_cap`, `val_cap` in the seat's `peers` fact).

- **Capacity is a guess made up front.** A table that fills refuses writes (`cannot publish ... the table is full`). Sizing it means predicting the lifetime of the peer's working set.
- **Durable entities fill it for ever.** A slot is never reused except for a `Gone` cell the reader has acknowledged (section 4b of `docs/shared-memory.md`). A chat message never goes `Gone`, so a peer that subscribes to the chat spends slots for as long as the seat lives. Observed on a live seat: a reactor table of 2048 slots filled, and the reactor stopped getting results (6168 `Cliff` and 256 `Chat` "table is full" lines in one log).
- **Reclamation covers one case.** 4b reclaims removed entities only. Cells of live entities nobody reads any more are not freed. (Scoping the subscription to three props per message cut the cost per message from about twenty cells to three; it did not remove the growth.)
- **Every peer carries the machinery.** Seqlock reads, epoch, the ack cell, spills (4c) and the retry of cells that did not fit are in the seat's driver and in each peer (`Reclaim` is called from seven crates and the seat).

What a reader wants is the current state of what its peer exports. v1 delivers what a reader subscribed to (`sub`, `val`, `resync`); v2 pushes every change of what the peer exports (below).

## 2. The model

- **Ordered frames over the control rings.** One ring per direction, as now (`graphlink_shm::Shm`, a `Transport`; the frame is a 4-byte length and JSON text). Frames are numbered (`n`) and acknowledged (`ack`) by `graphlink_core::order` as today. No cell table, no `-sc` / `-pc` regions.
- **State moves as `val` ops** (already in `docs/frames.md`): `val {id, r, props | gone | refused}`, pushed by the owner for every change of every entity it EXPORTS (section 2b), to every peer linked to it. `r` is the entity's revision; `gone` and `refused` are the existing bodies. No peer subscribes: `sub` / `unsub` are the v1 rules and are not used to deliver in v2.
- **Each side keeps a replica in its own memory of what the other side exports**: a map `eid -> {prop -> (value, r)}` fed by incoming `val`s. A `props` body merges into the entity, `gone` removes it, `refused` marks it. The memory of a link is therefore the size of what the owner exports, never of the history of the owner.
- **Resync by replay.** On connect, on reconnect and when the owner's `epoch` changed, the receiver sends `resync {have}` (the revision it holds per entity; empty on first join); the owner sends a `val` with the CURRENT value for each exported entity whose revision differs from `have` (all of them after an epoch change), then every later change follows as it happens. This is the rule v1 already has for a page; shared memory takes it instead of "read the table". `pause` (a hidden page) is unchanged and unused by peers.
- **Writes and the change feed are untouched** (section 5).

What moves from the seat's `peers.rs`: `publish()` (writes cells for every subscribed entity every turn) becomes "send a coalesced `val` for each exported entity that changed" and `follow()` (scans the peer's table and calls `feed_val`) becomes "apply an incoming `val` with `feed_val`". The seat's driver today sends no `val`, `resync` or `pause` over a peer link (I found none in `peers.rs`): the ops exist in the codec and are used by pages, not by peers.

## 2b. Push all: what a peer exports (operator, 2026-12-18)

- A peer **exports** the classes its packs name in their header with `EXPORT <Class>` (cliffhanger, `docs/c1f-layers.md` "Header lines"; the pack that exports a class owns it). The entities of an exported class are visible to other peers; everything else the peer owns is never sent. No other mechanism declares visibility.
- The owner **pushes every change of an exported entity** to every peer linked to it, with no subscription and no request: a changed value is a `val` (coalesced, section 3). A receiver never asks for a value to start receiving it.
- A peer that joins gets the current state of everything exported (the replay of section 2) and then the changes.
- **Reading a foreign entity** is a read of the replica and never creates a subscription. Before the first `val` of an entity it is the reasoned null `pending`; once the owner's state is replayed and the owner exports no such entity it is `absent`.
- An entity may carry several classes (`parents`), and what a receiver does with it is its own: a peer that serves every entity carrying a class (the head peer and the class Reactor) reads the replica for `parents` and needs no subscription by class.
- **Decided (the operator's):** an entity is exported by its OWN class (`EXPORT <Class>` in the peer's pack, docs/frames.md), never by a class only in its `parents`. Open: whether a replica needs a cap while exports are unbounded (decision 8 held that subscriptions were the pin; with push all, the exported classes are).

## 2c. A commit is one group (operator, 2026-12-18; built in graphlink-core 0.2.0: `Owner::commit`, `Op::End`, the replica's held groups; the seat's driver does not speak it yet)

The engine (cliffvm) commits a setter run whole or not at all and a round is the commit of its cascade (`babyseat docs/waves.md` 5f and 6). The link carries that and reads no meaning:

- **Groups.** The owner sends what a quiet round changed in exported entities as `val`s carrying the round number `t`, closed by `end {t}`. The receiver holds a group's `val`s and applies them together in one of its rounds, so no reader sees half a setter's writes. A group may span frames and chunks; `end` closes it. A lost or never-closed group is dropped at a resync.
- **An undone run sends nothing.** Its restored cells equal what was last sent to the link; the dirty set skips a key whose current value is the one last sent.
- **Batches.** `wr` takes `writes: [{id, prop, value}]`: the writes one setter run made to this owner's entities. The owner applies them as one setter run (all or none) and `res` answers the batch: `ok`, or `refused` with the reason. The link never retries a part.
- **No shared transaction.** A refusal after the sender's run committed is the sender's receipt; the link keeps no two-phase state.
- **Conflicts** (`res` carrying `r`, a batch carrying the revisions it read) are `waves.md` section 4 and not needed for the above.

## 3. Sender-side coalescing (required) and its bound

A reader that stops reading must not make the owner's memory grow without limit. The measurement (`docs/shm-bench.md`): `Shm::send` never blocks; when the ring is full it queues the rest in the sender's `pending` buffer, which has **no bound** (`pending_bytes` reports it). A burst of 10,000 changes of 1 KB over 300 keys to a reader that read once a millisecond queued **10.9 MB** over a 256 KiB ring; with the owner keeping the latest value per key and sending only when the ring had room, **0.34 MB**, 837 frames instead of 10,000, and the owner finished issuing the burst in 12 ms instead of 59.

**The rule.**
- Per link, the owner keeps a **dirty set**: the entities (and props) that changed since they were last sent. A change to an entity already in the set only marks it again.
- A turn takes entities from the set and sends **one `val` per entity** with its current props (several changed props of one entity share a frame; `r` is the entity's latest). Latest value per `(eid, prop)` is all a reader can use; the intermediate ones are never encoded.
- It sends only while the transport has room: `pending_bytes` is zero, or below the bound of the next paragraph. What does not go stays in the set (cost: one entry per dirty key; the value is read from the owner's state when the frame is made, so the set holds keys, not values; the bench's version held values, which is why it queued 0.34 MB for 300 keys).
- A write request (`wr`), its answer (`res`), `page`, `bye` and the rest are NOT coalescible (each is one event). They go through the same queue and obey the bound.

**The bound (decided).** Coalescing bounds the dirty set by the number of exported keys, not by the number of changes. The encoded `pending` buffer has its own bound, because a stalled reader could otherwise take frames for ever:
- While `pending_bytes` is at or above the bound, the owner **stops encoding from the dirty set**. The queue stops growing and the set keeps absorbing changes (the latest value per `(eid, prop)` is read when a frame is made, so nothing is lost). One-shot ops (`wr`, `res`, `page`, `bye`, ...) still queue; they are few.
- **A reader with nonempty frames outstanding and no acknowledgement of another nonempty frame for `stall` seconds is stalled**: the owner sends `bye {why: "overloaded"}`; the reader must reconnect and resync by replay. ACK-only frames are sequenced but do not occupy the window or require a reply; acknowledging only those frames does not reset the stall clock.
- **The limits are tight in bytes and generous in time.** The reader is on the same machine, but a slow reader is not only CPU starvation (the seat reads its rings between turns of its one loop; a peer may sit in a blocking call). A stall costs the owner only the keys, so the byte bound can be small; dropping the link costs a full replay, so the time is long.
- Blocking the caller of `send` was refused: the owner's loop is the seat's loop, one slow peer would stall the seat.
- **Owner's numbers, declared with the peer and with no default:** the queue bound in bytes (`queue_bytes`), the window of unacknowledged frames (`window`, `docs/frames.md`'s open item; the owner's signal for the bound), and `stall` (60 s here). A link made without them does not start.

Also needed, not built: a heartbeat for a peer that dies without closing (`docs/shared-memory.md` lists it as not built); option 2 gives a stalled-reader rule from `ack` without a new op.

## 4. Large values: transparent chunking (decided)

A frame must fit the ring: `Shm::send` returns an error when `4 + body.len() > ring` (verified in `graphlink-shm/src/lib.rs`), so today a value larger than about the ring cannot be sent at all; the cell table spilled such values over several slots (4c).

**Decided: the link layer chunks, and the peers never see it.**
- A `val` whose encoded frame would not fit the frame limit is cut by the link into numbered parts of one generation (`chunk {gen, part, of}` carrying a piece of the value's JSON text) and reassembled before the replica is applied. The caller of `send` and the replica's sink see whole values only.
- **Reassembly is bounded**: a reader holds at most the owner-declared number of bytes in half-received values (`reassembly_bytes`, no default); a value that would exceed it is refused as `val {refused: "value larger than the limit"}` for its entity, as a cell the table could not hold was `Refused`.
- **The limit of one value is then a sanity limit** (the peer's declared `val_cap`), not the frame limit.
- **A resync drops half-received chunks.** A newer generation of the same `(eid, prop)` replaces an older one still in flight.
- Chunks of one value are sent in order but may be interleaved with other frames; the coalescer sends a value's chunks only while the transport has room (the bound of section 3 counts them).

## 5. Writes, the change feed, refusal: unchanged

- `wr {wid, id, prop, value}` and `res {wid, ok | refused}` stay: a peer's write to the seat is carried to the owner and answered; refusal reasons stay text. The seat's c1f verdict (`LinkWrite.verdict`, the fact `peer_writes`, token `grants`) is not touched.
- `changes {qid, since}` and its `page` stay: the authored change feed the reactor reads (`Op::Changes`, cliffvm 0.5.6) is already an event stream; it is not replaced by `val`.
- A write the owner refuses lands on the writer as today; a `res` the peer never answers is the writer's problem as today (the seat times out a silent page, not a peer: not changed here).
- An entity of another namespace is still never written by this link, and a peer still owns only its namespace.

## 6. Versions and migration

- **Negotiation exists.** `hello` lists every version its sender speaks in `support`; the receiver picks the highest in common (`negotiate`, `Link::highest`); a `hello` is decodable in every version. v2 is `support: [1, 2]` during the migration. A peer that speaks only 1 and a seat that speaks both settle on 1, and nothing changes for that link.
- **What v2 changes on the wire:** the `val`, `sub`, `unsub`, `resync` ops are used between local peers (they exist), the coalescing and bound rules of section 3 apply, and no cell regions are made. Nothing else in a frame changes.
- **Dual stack until the end.** A seat keeps making `-sc` for a peer that cannot speak 2. This needs `hello` to be settled BEFORE a cell region is touched. **Not verified**: the seat makes `-sc` when it declares the peer, before any hello (`peers.rs`, `from_fact`), and each peer attaches it; the first implementation step is to make the regions lazy (made when the negotiated version is 1) and check every component's order.
- **Order of work** (each step released in its own repository before the next relies on it: graphlink, then cliffvm, then the peers' binaries, then the seat's pin):
  1. `graphlink-core`: `support: [1, 2]`; a shared **replica** (apply `val`, `unsub`, resync) and a shared **dirty set / coalescer** so no component writes its own; the queue bound in `graphlink-shm`'s `Shm::send` (a bound the caller gives: no default). Files: `graphlink-core/src/{frame,link,order}.rs` (+ new `replica.rs`, `coalesce.rs`), `graphlink-shm/src/lib.rs`.
  2. cliffvm `src/peers.rs`: `publish`/`follow`/`Reclaim` replaced for v2 links by the coalescer and the replica (`h.feed_val` is the replica's sink, as now); the cell regions lazy.
  3. The peers that publish cells today: `graphlink-os/src/peer.rs`, `graphlink-react/src/peer.rs`, `graphlink-claude/src/peer.rs`, `graphlink-openai/src/peer.rs`, `graphlink-anthropic/src/peer.rs`, `graphlink-store-bridge/src/peer.rs` (the last four are forks of one plumbing; the streamed answer, `Chunk` after `Chunk`, is naturally a run of `val`s).
  4. `graphlink-bridge/src/lib.rs`: it translates TCP frames to cells and back; with both sides events it forwards frames (renumbered) and drops the cell code.
  5. Out of this repository: membrama's peer (the first user of 4b), the packs' declarations of `slots`, `key_cap`, `val_cap` (unused by v2 links).
  6. When every item above has released a v2 build and one release cycle has passed: remove v1, `cells.rs`, `Reclaim`, and sections 2 to 4c of `docs/shared-memory.md` (**decision 5**).
- **Tests the implementation must carry** (written first): a change of an exported entity reaches a linked peer that never subscribed; an entity that is not exported is never sent; a peer that joins late gets the current state of everything exported; a foreign read is `pending` before the first `val` and never subscribes; a replica converges to the owner's state after any order of changes, a kill -9 of either end, and a resync; 100,000 durable exported entities leave the replica's memory bounded by what the reader holds; a stalled reader never grows the owner past the bound; coalescing yields the same final state as sending every change; a v1-only peer on a v2 seat still works.

## 7. What the benchmark did NOT measure

From `docs/shm-bench.md`: only two processes on one Apple-silicon Mac, not idle (load average 5 to 13), one run for the codec and burst cases, two for latency and throughput, no confidence intervals. Not measured: a real peer workload (the reactor's windows), several subscribers or peers at once, the CPU a polling reader burns, the memory of a replica and the cost to apply events to it, Linux, other ring sizes, a reconnect and a resync (events need a replay of current values; not built), and CBOR frames on the ring (not built; `Shm` carries JSON text). What it did measure: at 16 B to 1 KB an event costs about 3 to 5 microseconds more than a cell read at the median (5 against 1, 9 against 3) with the worst case under 100 microseconds; at 64 KB it is about twice (189 against 95); throughput is 2 to 7 times lower than the owner's cell writes at small sizes (the two counts are not the same thing); a slow reader costs the owner nothing with cells and an unbounded queue with naive events.

**Measurement to run on the first implementation** (on this machine, one at a time, and on Linux in CI): (1) the reactor against a seat, 1,000 and 10,000 messages and a churn of 30 clifflets: end-to-end time from a message to its reply, p50 and p99, v1 against v2; (2) three peers subscribed at once, change rate against CPU of the seat; (3) resync: a peer reconnecting to a seat with 10,000 entities subscribed, time to a settled replica; (4) the replica's resident memory per 1,000 entities and per 1,000 subscribed props; (5) a reader that stalls for 10 s under a steady change rate: peak `pending_bytes` with the bound and the coalescer on.

## 8. Decisions (taken by the operator; the numbers stay the owner's)

1. **Queue bound.** Stop encoding from the dirty set at the bound; drop the link as `overloaded` when `ack` stalls. Tight in bytes. The size is declared per peer (`queue_bytes`), no default.
2. **The limit of one value.** A sanity limit (the peer's declared `val_cap`), not the frame limit; larger values refused. Chunking carries anything under it.
3. **Chunking: adopted, transparent** to the peers (section 4). `reassembly_bytes` is declared per peer, no default.
4. **CBOR on the ring.** JSON text for the first v2; measure again in the implementation (item 4 of section 7 and `docs/shm-bench.md`).
5. **When v1 is removed.** After every listed component has a v2 release plus one release cycle. The date, if the operator wants one, is theirs.
6. **The window of unacknowledged frames.** It is the owner's signal for the bound; declared per peer (`window`), no default.
7. **The stalled-reader time: 60 seconds** without the reader's `ack` advancing; a named parameter (`stall`), derived from `ack` (no new op).
8. **A cap on a replica's memory per peer.** None first; measure before choosing. (With push all the pin is the owner's export set, section 2b.)
9. **What an owner exports: the classes its peer pack `EXPORT`s** (section 2b; operator, 2026-12-18), pushed to the peers whose peer packs `IMPORT` that pack (the link graph is the import graph; `hello` carries the pack and its major version). An entity is exported by its OWN class; a class only in `parents` does not export it. The state tells the link (`State::is_exported`), the link reads no class names. Design: membrane `docs/graph-link.md` section 20 and `docs/c1f-layers.md`, "A peer pack".

**Numbers declared by the owner of each peer:** `queue_bytes`, `window`, `reassembly_bytes` and `stall_s`, with no defaults. **Built in this tree:** negotiation, the core coalescer and replica, and the v2 side used by `graphlink-os`, `graphlink-react`, `graphlink-claude`, `graphlink-openai`, `graphlink-anthropic` and `graphlink-store-bridge`; they fall back to v1. **Not built:** the engine's migration (section 6, step 2), `graphlink-bridge` v2 (step 4), the removal of v1, and the measurements of section 7.
