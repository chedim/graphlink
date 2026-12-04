# Protocol v2: events only (a DESIGN; nothing here is built; #1143)

Status: **design, for the operator's decisions (section 8).** No code changes with this page, nothing is deleted: v1 (the cell table of `docs/shared-memory.md`, sections 2 to 4c) keeps working until section 6's migration is done. Grounded in the code of this repository at the time of writing (`graphlink-core/src/frame.rs`, `link.rs`, `order.rs`; `graphlink-shm/src/lib.rs`, `cells.rs`), in cliffvm's `src/peers.rs` (the seat's peer driver) and in the measurement `docs/shm-bench.md` (PR #50, branch `shm-bench`; numbers quoted from it). Where I have not verified something it says so.

## 1. Why

Between a seat and a local peer, shared state lives in a **cell table**: one slot per `(eid, prop)`, a fixed number of slots chosen when the peer is declared (`slots`, `key_cap`, `val_cap` in the seat's `peers` fact).

- **Capacity is a guess made up front.** A table that fills refuses writes (`cannot publish ... the table is full`). Sizing it means predicting the lifetime of the peer's working set.
- **Durable entities fill it for ever.** A slot is never reused except for a `Gone` cell the reader has acknowledged (section 4b of `docs/shared-memory.md`). A chat message never goes `Gone`, so a peer that subscribes to the chat spends slots for as long as the seat lives. Observed on a live seat: a reactor table of 2048 slots filled, and the reactor stopped getting results (6168 `Cliff` and 256 `Chat` "table is full" lines in one log).
- **Reclamation covers one case.** 4b reclaims removed entities only. Cells of live entities nobody reads any more are not freed. (Scoping the subscription to three props per message cut the cost per message from about twenty cells to three; it did not remove the growth.)
- **Every peer carries the machinery.** Seqlock reads, epoch, the ack cell, spills (4c) and the retry of cells that did not fit are in the seat's driver and in each peer (`Reclaim` is called from seven crates and the seat).

What a reader wants is the current state of what it subscribed to. v1's frames already say that (`sub`, `val`, `resync`); the shared-memory fast path is the only part that does not.

## 2. The model

- **Ordered frames over the control rings.** One ring per direction, as now (`graphlink_shm::Shm`, a `Transport`; the frame is a 4-byte length and JSON text). Frames are numbered (`n`) and acknowledged (`ack`) by `graphlink_core::order` as today. No cell table, no `-sc` / `-pc` regions.
- **State moves as `val` ops** (already in `docs/frames.md`): `val {id, r, props | gone | refused}`, pushed by the owner for what the other side subscribed to. `r` is the entity's revision; `gone` and `refused` are the existing bodies. `sub` / `unsub` (id or prefix, `props?`, `limit?`) are unchanged.
- **Each side keeps a replica in its own memory of ONLY what it subscribed to**: a map `eid -> {prop -> (value, r)}` fed by incoming `val`s. A `props` body merges into the entity, `gone` removes it, `refused` marks it. An `unsub` frees the entity's replica. The memory of a link is therefore the size of its subscriptions, never of the history of the owner.
- **Resync by replay.** On connect, on reconnect and when the owner's `epoch` changed, the subscriber sends its `sub`s and a `resync {have}`; the owner sends a `val` with the CURRENT value for each subscribed entity whose revision differs from `have` (all of them after an epoch change), then the live ones follow. This is the rule v1 already has for a page; shared memory takes it instead of "read the table". `pause` (a hidden page) is unchanged and unused by peers.
- **Writes and the change feed are untouched** (section 5).

What moves from the seat's `peers.rs`: `publish()` (writes cells for every subscribed entity every turn) becomes "send a coalesced `val` for each subscribed entity that changed" and `follow()` (scans the peer's table and calls `feed_val`) becomes "apply an incoming `val` with `feed_val`". The seat's driver today sends no `val`, `resync` or `pause` over a peer link (I found none in `peers.rs`): the ops exist in the codec and are used by pages, not by peers.

## 3. Sender-side coalescing (required) and its bound

A reader that stops reading must not make the owner's memory grow without limit. The measurement (`docs/shm-bench.md`): `Shm::send` never blocks; when the ring is full it queues the rest in the sender's `pending` buffer, which has **no bound** (`pending_bytes` reports it). A burst of 10,000 changes of 1 KB over 300 keys to a reader that read once a millisecond queued **10.9 MB** over a 256 KiB ring; with the owner keeping the latest value per key and sending only when the ring had room, **0.34 MB**, 837 frames instead of 10,000, and the owner finished issuing the burst in 12 ms instead of 59.

**The rule.**
- Per link, the owner keeps a **dirty set**: the entities (and props) that changed since they were last sent. A change to an entity already in the set only marks it again.
- A turn takes entities from the set and sends **one `val` per entity** with its current props (several changed props of one entity share a frame; `r` is the entity's latest). Latest value per `(eid, prop)` is all a reader can use; the intermediate ones are never encoded.
- It sends only while the transport has room: `pending_bytes` is zero, or below the bound of the next paragraph. What does not go stays in the set (cost: one entry per dirty key; the value is read from the owner's state when the frame is made, so the set holds keys, not values; the bench's version held values, which is why it queued 0.34 MB for 300 keys).
- A write request (`wr`), its answer (`res`), `page`, `bye` and the rest are NOT coalescible (each is one event). They go through the same queue and obey the bound.

**The bound.** Coalescing bounds the dirty set by the number of subscribed keys, not by the number of changes. The encoded `pending` buffer still needs its own bound, because a stalled reader can still take frames forever. Options at the bound:
1. Stop encoding from the dirty set while `pending_bytes` is above the bound (so the queue stops growing and the set keeps absorbing changes); one-shot ops (`wr`, `res`, ...) still queue, and are few.
2. As 1, and when the reader's `ack` has not advanced for a time the owner counts the link stalled: `bye {why: "overloaded"}`, drop the replica, the reader reconnects and resyncs by replay.
3. Block the caller of `send` (refused: the owner's loop is the seat's loop; one slow peer would stall the seat).
The bound's size, the time in option 2 and the window of unacknowledged frames (`docs/frames.md`: "not set here") are numbers for the operator: **decisions 1, 6 and 7**. The seat's own loop never waits for a peer.

Also needed, not built: a heartbeat for a peer that dies without closing (`docs/shared-memory.md` lists it as not built); option 2 gives a stalled-reader rule from `ack` without a new op.

## 4. Large values

A frame must fit the ring: `Shm::send` returns an error when `4 + body.len() > ring` (verified in `graphlink-shm/src/lib.rs`), so today a value larger than about the ring cannot be sent at all; the cell table spilled such values over several slots (4c). Options:
1. **A limit per value, refused beyond it.** The peer's declared `val_cap` becomes the limit of one prop's JSON text; a larger value is sent as `val {refused: "value larger than the limit"}` for that entity, as a cell the table could not hold was `Refused`. No new op.
2. **Chunked `val`**: the value's JSON text cut into parts (`part`, `of`, a generation) reassembled by the replica before it is applied; the same idea as 4c's pieces, without the table.
3. **Raise the ring**: not a solution (the ring is per peer and fixed in RAM).
Pick: option 1 now (the reactor's windows and the chat's texts fit the 64 KB `val_cap` Memo's peers declare); option 2 only when a real value does not fit (**decisions 2 and 3**).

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
- **Tests the implementation must carry** (written first): a replica converges to the owner's state after any order of changes, a kill -9 of either end, and a resync; 100,000 durable entities with a 3-prop subscription leave the replica's memory flat and an `unsub` frees it; a stalled reader never grows the owner past the bound; coalescing yields the same final state as sending every change; a v1-only peer on a v2 seat still works.

## 7. What the benchmark did NOT measure

From `docs/shm-bench.md`: only two processes on one Apple-silicon Mac, not idle (load average 5 to 13), one run for the codec and burst cases, two for latency and throughput, no confidence intervals. Not measured: a real peer workload (the reactor's windows), several subscribers or peers at once, the CPU a polling reader burns, the memory of a replica and the cost to apply events to it, Linux, other ring sizes, a reconnect and a resync (events need a replay of current values; not built), and CBOR frames on the ring (not built; `Shm` carries JSON text). What it did measure: at 16 B to 1 KB an event costs about 3 to 5 microseconds more than a cell read at the median (5 against 1, 9 against 3) with the worst case under 100 microseconds; at 64 KB it is about twice (189 against 95); throughput is 2 to 7 times lower than the owner's cell writes at small sizes (the two counts are not the same thing); a slow reader costs the owner nothing with cells and an unbounded queue with naive events.

**Measurement to run on the first implementation** (on this machine, one at a time, and on Linux in CI): (1) the reactor against a seat, 1,000 and 10,000 messages and a churn of 30 clifflets: end-to-end time from a message to its reply, p50 and p99, v1 against v2; (2) three peers subscribed at once, change rate against CPU of the seat; (3) resync: a peer reconnecting to a seat with 10,000 entities subscribed, time to a settled replica; (4) the replica's resident memory per 1,000 entities and per 1,000 subscribed props; (5) a reader that stalls for 10 s under a steady change rate: peak `pending_bytes` with the bound and the coalescer on.

## 8. Decisions for the operator (none is taken; no constant is chosen here)

1. **The bound of the sender's queue** (`pending_bytes`) and what happens at it. Options: stop encoding from the dirty set at the bound (1); plus drop the link as `overloaded` when `ack` stalls (2); block (3, refused above). Pick: 1 with 2; the number is yours (the bench's naive burst reached 10.9 MB over a 256 KiB ring, coalesced 0.34 MB, which only says the bound is far below the former).
2. **The limit of one value** (and so of a frame; a frame can never exceed the ring). Options: the peer's declared `val_cap` as the limit, larger values refused (1); chunking (2). Pick: 1.
3. **Chunked `val`** at all. Options: never; when a real value does not fit. Pick: when a real value does not fit.
4. **CBOR on the ring.** Options: JSON text as now; CBOR frames via the existing `upgrade encoding`. The bench shows no difference up to 1 KB and CBOR about a third of the encode time at 64 KB. Pick: JSON for v2's first version, measure again in the implementation.
5. **When v1 is removed.** Options: after every listed component has a v2 release and one release cycle; a date; never (keep both). Pick: after every component and one cycle; the date is yours.
6. **The window of unacknowledged frames** (`docs/frames.md`, decision left open) which the bound of decision 1 can use as its signal. Pick: use it as the signal; the number is yours.
7. **The time after which a reader whose `ack` has not advanced is a stalled link** (option 2 of decision 1). Pick: derive it from `ack` (no new op); the time is yours.
8. **A cap on a replica's memory per peer.** Options: none (subscriptions are the pin; `sub.limit` already refuses a prefix that matches more than it); a byte cap that evicts and resubscribes. Pick: none first; measure (item 4 of section 7) before choosing.
