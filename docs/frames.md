# Frames and version negotiation (spec for graphlink-core)

The unit of ordering is the **frame**, a JSON object (the CBOR encoding for devices is a later slice; it carries the same map):

```
{"v": 1, "n": 7, "ack": 4, "ops": [ ... ]}
```

- `v`: the protocol version this frame is written in.
- `n`: the sender's frame counter (this slice only carries it; ordering and duplicate rules come with the next slice).
- `ack`: the highest `n` the sender has taken from the peer.
- `ops`: the operations, in order.

## Ops of this slice

| `op` | fields | meaning |
|---|---|---|
| `hello` | `ns`, `build`, `epoch`, `have`, `support`, `token`, `seek?`, `pack?` | open: who I am (`token`, optional: my credential, a JWT; the receiving side that asks for one checks it with `graphlink-auth::check_hello`: it must verify and its `ns` claim must be the `ns` of this hello; omitted from the wire when there is none), my boot epoch, the revision I hold per subscribed id (`have`, empty on first join), every protocol version I can speak (`support`, a non-empty list), and `seek` (v3, optional, omitted when absent): the namespace the sender wants this link to reach — a router fronts it and forwards (see "Routing") |
| `failed` | `support`, `why` | the answer to a `hello` with no version in common; `support` is what the sender speaks; the sender closes after it |
| `sub` | `id` or `prefix`, `props?`, `limit?` | subscribe; a prefix is bounded by `limit` and REFUSED, not truncated, when more match |
| `unsub` | `id` or `prefix` | drop |
| `end` | `t` | closes the group of `val`s of round `t` (0.2.0): the receiver applies the group in one round of its own |
| `val` | `id`, `r`, `t?`, `rid?`, then `props` or `gone` or `refused` | the current value of a node; `r` its revision; `rid` names the `read` it answers (a pushed value has none) |
| `read` | `id`, `props`, `rid` | read once, no subscription; answered by a `val` carrying `rid` |
| `wr` | `wid`, then `id`, `prop`, `value`, or `writes: [{id, prop, value}]` | forwarded write request; the batch form is the writes ONE setter run made to ONE peer, in the order they were made (two or more; one write stays the plain `id`/`prop`/`value` form). The seat's door (`entity_create`) makes an entity by writing its props in one setter run, so a create arrives as one batch. The owner answers the whole batch with ONE `res`: `ok`, or `refused` for the whole batch, all or nothing (see `graphlink_core::batch` below) |
| `res` | `wid`, then `ok` or `refused` | the answer to a `wr`: one per `wid`, a batch included |
| `bye` | `why` | close |
| `q` | `qid`, `prefix` or `class` (exactly one), `after?`, `limit?` | a paged query: the entities under a prefix or of a class, after the id `after` |
| `page` | `qid`, `rows`, `next?`, `total?` | the answer to a `q`; `rows` are JSON objects the owner chooses, `next` the `after` for the following page (absent on the last), `total` the count when the owner knows it |
| `changes` | `qid`, `since` | a mind asking the owner for its AUTHORED change feed since `since` (a seq), answered by `page` with the same `qid` (each row `{seq, eid, prop, new, by}`): the raw churn, filtered by what the mind subscribed to. This is a POLL; `signals` below is the push a mind reacts to |
| `resync` | `have` | after a reconnect: the revision held per subscribed id; the owner sends only the nodes whose revision differs (a changed `epoch` in the owner's `hello` means resend all) |
| `pause` | `have` | the peer is hidden: the owner stops sending `val` and keeps only revisions; a `resync` wakes it. Read from babyseat `docs/graph-link.md` ("a hidden page sends `pause` (a `hello` with `have`)"): the op carries the same `have` as `resync` |
| `signals` | `since` | subscribe to the owner's SIGNAL channel from `since` (the last `seq` acked; 0 to start). The channel carries the OWNER's **uncovered getters** — a getter nothing else handles — whose new value is a signal for a mind. The owner PUSHES `signal` ops and holds un-acked ones, re-sending them on `signals` (one-shot, **at-least-once per subscribed client**) |
| `signal` | `seq`, `eid`, `cls`, `prop`, `value`, `by?` | one signal, pushed (owner → peer): the uncovered getter `prop` of `eid` (class `cls`) changed to `value`; `seq` is monotonic per owner; `by` is the CAUSE, the round-origin writer, so a mind ignores its own consequences |
| `ack` | `seq` | the peer has consumed every signal up to `seq`: the owner may drop them (the channel's one-shot rule) |

- **`pack` in a `hello`** (0.2.0): `{name, major, imports: [[pack, major]]}`, the sender's peer pack (docs/c1f-layers.md in the membrane repository, "A peer pack"). When one side's `imports` name the other's pack at another major, both sides fail the link (`failed`, no value moves). A hello with no `pack` is not checked.
- **`t` on a `val` or a `chunk`** (0.2.0): the round it belongs to; the pieces of a big value are reassembled as they arrive and applied with the group at its `end`.

## Routing: `seek`, a router, loops (v3)

Protocol 3 adds one optional field to `hello`: `seek`, the namespace the sender wants the link to reach (`{"ns": "kitchen", "ttl": 8, "path": []}`). The address schema does not change (a router is reached by `host:port`); the target namespace travels in the hello.

- A client that does not own `kitchen::` (a host resolver) opens a link to a router, puts `seek` in its `hello`, and lists 3 in `support`. `graphlink-bridge connect <router> --seek kitchen --seek-ttl <n>` is such a client: the bridge dials the router, asks it to front `kitchen`, and shows that namespace to its seat as if it were the remote, so the seat and the graph never see the router.
- A router that agrees version 3 **fronts** the sought namespace: its own `hello` says `ns` = that namespace, so the client sees the link as the owner's. It picks the next hop from its route table, opens a link to it presenting the client's namespace and token and the same `seek`, and forwards the client's `sub`, `unsub`, `read`, `wr`, `q`, `resync`, `pause` to the next hop and the next hop's `val`, `res`, `page`, `signal`, `ack` back. The next hop is the owner itself (which ignores `seek` and serves its namespace) or another router (which seeks on). The owner, and the graph, never learn a router was involved.
- **Loops and lives.** Each router appends its name to `seek.path` and spends one `ttl`. A router that finds its own name in `path`, or receives a `ttl` of 0, refuses with `bye`.
- A link that did not agree version 3 ignores `seek`; a router that cannot route a seek answers `bye` (`no route`).
- The token in the client's `hello` is forwarded outward, so a `--secret-file` on any hop still authenticates the original requester.

## Rules

- **Unknown is ignored, never an error.** A receiver ignores unknown fields of a known op, and keeps an op it does not know as `Op::Unknown` (the original JSON) so it can pass it on or drop it. A device that does not implement an op answers `refused: unsupported` when the op expects an answer.
- **A frame that is not a JSON object with an `ops` array, or an op that is not an object with an `op` string, or a known op with a required field missing or of the wrong type, is a decode error** (the receiver closes the link with `bye`).
- **Version negotiation.** A `hello` lists every version its sender speaks in `support`. The receiver picks the HIGHEST version both speak and writes every later frame in that version. If there is none, it answers `failed` with its own `support` and closes; the sender may retry with a version from that list. The `hello` itself is written in the highest version its sender speaks, so a peer that speaks only older versions can still decode it (a `hello` is decodable by every version: it is the one op whose shape never changes).
- Version 1 remains the default. Version 2 is offered by configured peers (`support: [1, 2]`); its event transport and migration status are in [events-v2.md](events-v2.md).
- **Delivery differs by version.** In v1 a peer receives what it subscribed to (`sub`, `unsub`). In v2 the owner pushes every change of every entity it exports to every linked peer, with no subscription: [events-v2.md](events-v2.md) section 2b.

## Ordering (`n` and `ack`)

- Each side numbers the frames it sends 1, 2, 3, ... (`n`) and puts the highest `n` it has taken from the peer in `ack` (0 before any). Frames of one link are processed in `n` order.
- A frame whose `n` is not above the highest taken is a **duplicate** (a retried request) and is dropped. A frame whose `n` skips one is a **gap**: it is not taken, and the receiver is told which `n` was expected. What a gap means (ask again, resync, close) is the engine's decision; the counters only report it.
- `ack` only moves forward and never names a frame that was not sent; an ack that does either is ignored by the sender (`Outbox::acked` says so). It cumulatively covers all frames up to that number, including empty frames.
- An accepted nonempty v2 frame needs an acknowledgement even if all its ops are unknown and no events are emitted. An ACK-only frame has empty `ops`, consumes a sequence number and is not itself answered with an ACK-only frame. `unacked()` counts every frame not yet acknowledged; `outstanding()` counts only nonempty frames. The v2 owner's window and stall rule use the latter; progress means acknowledging a nonempty frame.
- How many frames may be unacknowledged before the sender stops (the window) is not set here: it is a number for the operator.

## Upgrade (moving a link to another transport or encoding)

Two peers that began on one transport (TCP) may move to another (shared memory) or to another encoding (CBOR) without losing their place.
- `upgrade` carries a proposal: `transport: "shm"` with `name` (the name of the region the PROPOSER made: the acceptor opens that name and nothing else, and checks the region's magic before trusting a byte of it), `ring_bytes`, `slots`, `key_cap`, `val_cap` (the capacities it was made with, all the proposer's numbers); or `encoding: "json" | "cbor"`. Exactly one of `transport` and `encoding`.
- The peer answers `upgraded` (the same proposal, copied) when it has attached, or `upgrade_refused` with a `why` when it cannot (another machine, no permission, no such region): the link stays on the transport it had.
- Between `upgrade` and its answer the proposer sends nothing (`Link::send` is an error; the caller holds its frames). On the answer both sides switch, and **the counters go on**: the frame after `upgraded` is the next `n`. TCP carries nothing between the two, so frame order is kept, and it may be closed after the switch.
- When both peers propose at once, the INITIATOR's proposal stands (the side that opened the connection, or made the control region: `Me.initiator`): the initiator ignores the other's proposal, and the other gives up its own and gets `Event::UpgradeProposed` for the initiator's. A second proposal while one is waiting for our answer, and an `upgraded` or `upgrade_refused` nobody asked for, are refused.
- A region NAME, not a path: on Unix a `shm_open` name (RAM only; macOS allows 31 characters at most, so a name is short and unique: a label of the namespace, a unique token, and the part); on Windows a named file mapping, later. Which backend is the crate's business; the op does not change.
- `Link` is sans-I/O here too: `propose`, `accept_upgrade` and `refuse_upgrade` return frames, `Event::UpgradeProposed`, `Upgraded` and `UpgradeRefused` tell the caller; the caller attaches the region and switches the transport.

## A link and a transport

- **`Link`** is the state machine of one link to one peer, with no I/O (`with_token` sets the credential its `hello` carries; the link only carries it, it never verifies). `open()` returns our `hello` (frame 1, written in the highest version we speak). `receive(frame)` takes a frame from the peer and returns events for the engine, and maybe a frame to send straight back. `send(ops)` returns the next frame once the link is open (our hello sent and the peer's taken); before that it is an error.
- **`batch`** (`graphlink_core::batch`) is what every peer that takes seat writes goes through, so none can drop the batch form. `batch::writes(&event)` turns a received `wr` (plain or batch) into `Writes`: the `wid` and the writes in order. `Writes::run(peer, made, apply, discard)` applies them in ONE turn, in order, with the peer's own `apply(id, prop, value) -> Option<refusal>`; the first refusal stops the batch and is the one refusal the peer answers (a plain `wr` is one write and runs `apply` alone). All or nothing is as far as the peer can undo: an entity the batch started (`made(id)` was false before its first write) is taken back with `discard(id)` when the batch is refused (the peer forgets its draft and what the batch made of it); a write to an entity that was already made is applied when it is reached and stays (the peer cannot take it back). A peer that makes an entity from props written one at a time (`graphlink_core::draft::Drafts`) is served by the turn alone: all the writes of the batch arrive in the same turn, so the entity is made once, after the last. `Writes::last(f)` moves the writes `f(id, prop)` picks to the end (a peer whose one prop starts the entity, as the `command` of a Process, asks for it to come after the others).
- **Events:** `Opened` (the peer's hello, with its `peer_token`, and the agreed version), `Op` (an op from the peer, in order, once), `Duplicate`, `Gap`, `Failed` (no version in common, or the peer said so), `Closed` (the peer said `bye`; its `Op(Bye)` is delivered first), `Refused` (an op before the peer's hello, or a frame in a version that was not negotiated). A frame that is a duplicate or a gap delivers no ops. A closed link ignores everything.
- **`Transport`** is the one edge that touches the outside: `send(&Frame)` queues a frame, `recv()` returns the next frame that arrived or `None`, and neither waits. The library starts no thread for it; the engine polls it at the end of a round. `pipe()` gives two connected in-memory ends (frames cross as JSON) for tests.

## Decisions (the operator's; nothing here sets them)

1. The version number of the first protocol is `1`.
2. Counting starts at 1 and goes up by one per frame.
3. `res` does not carry the node's revision `r` yet (babyseat `docs/waves.md`, section 6); it is added only when the operator agrees.
