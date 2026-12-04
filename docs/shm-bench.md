# Cells against events over the rings: a measurement (#1143)

Status: a MEASUREMENT of what is built, not a design. Source: `graphlink-shm/examples/shm_bench.rs` (`cargo run --release -p graphlink-shm --example shm_bench [codec|lat|thr|burst|all]`). Question it answers: if a peer's shared state moved from the cell table (`graphlink_shm::cells`) to change events over the control rings (`graphlink_shm::Shm`, frames as the protocol carries them today), what does it cost in latency, throughput and behaviour under a slow reader?

## Method

- Two PROCESSES on one machine: the owner is the bench process, the reader is a child of the same binary. Wall-clock microseconds (`SystemTime`) are the one clock they share; a value carries its send time in its first 16 bytes.
- **Cells (A):** the owner `Cells::put`s `(eid, "p")` cells; the reader (`CellsReader`) polls with `get` (busy loop) or, in the burst case, scans all 300 keys on each poll. Value size = bytes of one string value (the cell stores it as CBOR).
- **Events (B):** the owner sends one `Op::Val` frame per change through the real `Shm` transport (a ring of 262144 bytes per direction, the size Memo's peers declare); the reader busy-loops on `recv`. Frames are JSON text on the ring (all `Shm` carries today).
- **Latency:** 3000 updates to ONE key paced at 2000/s (so nothing queues); latency = reader sees it minus the stamp in the value.
- **Throughput:** as many changes as the owner can make over 64 keys (300000 x 16 B, 100000 x 1 KB, 3000 x 64 KB), then a "done" marker; time = until the reader has the final state (`changes/s` = changes made / that time).
- **Burst:** 10000 changes of 1 KB over 300 keys issued as fast as possible; the reader sleeps 1 ms between reads (a deliberately slow reader). Events are run naively (one frame per change) and coalesced (the owner keeps a dirty map of the latest value per key and sends it only when its queue is empty, i.e. when the ring has had room).
- **Codec:** one process, no reader: the CPU of encoding/decoding a `Val` frame as JSON text and as CBOR, and of a cell `put`/`get`.
- Machine: an Apple-silicon Mac, release build, NOT idle (load average 5 to 13 during the runs: a seat, browsers and the window server were running). The cases ran one at a time. `lat` and `thr` were run twice; the two runs agree within a few percent, the numbers below are the first run.

## Numbers

Latency, one-way, microseconds (p50 / p99 / max):

| value | cells | events |
|---|---|---|
| 16 B | 1 / 3 / 144 | 5 / 15 / 65 |
| 1 KB | 3 / 7 / 30 | 9 / 20 / 94 |
| 64 KB | 95 / 128 / 194 | 189 / 219 / 430 |

Throughput (changes the owner made per second until the reader had the final state):

| value | cells | events | events/cells |
|---|---|---|---|
| 16 B | 2,450,000 | 368,000 | 0.15 |
| 1 KB | 603,000 | 195,000 | 0.32 |
| 64 KB | 15,750 | 8,230 | 0.52 |

The reader never fell behind in these runs (the events' queue peaked at 0 bytes). The cells reader sees only the final value of each key (64 keys), by design; the events reader decodes every one of the changes (300001, 100001, 3001 frames).

Burst, 10000 changes over 300 keys of 1 KB, reader sleeping 1 ms between reads:

| | owner issues the 10000 | reader has the final state | frames sent | peak bytes queued in the owner |
|---|---|---|---|---|
| cells | 21.6 ms | 22.6 ms (18 polls, a scan of 300 keys = 125 us; it saw 4643 distinct updates) | n/a | 0 (fixed table) |
| events, one frame per change | 58.9 ms | 12,559 ms | 10000 | 10,888,816 |
| events, coalesced by the owner | 12.4 ms | 1,051 ms | 837 | 335,590 |

CPU of the encodings alone (nanoseconds per operation, one process):

| value | frame JSON bytes / CBOR bytes | JSON encode / decode | CBOR encode / decode | cell put / get |
|---|---|---|---|---|
| 16 B | 101 / 76 | 2243 / 1685 | 1878 / 1730 | 286 / 240 |
| 1 KB | 1109 / 1086 | 2894 / 1916 | 1990 / 1820 | 723 / 539 |
| 64 KB | 65621 / 65600 | 32066 / 14043 | 10305 / 8835 | 28552 / 17270 |

## What the numbers say

- At 16 B to 1 KB an event costs about 3 to 5 microseconds more than a cell read at the median (5 against 1, 9 against 3) and the worst case stays below 100 microseconds; at 64 KB it is about twice (189 against 95), both dominated by copying the value.
- The owner makes 2 to 7 times more changes per second into cells than into events at small sizes, 2 times at 64 KB. The two numbers do not count the same thing: the cells' count includes changes the reader never saw (it reads the latest value); the events' count is changes delivered.
- With a reader that stops reading, `Shm::send` never blocked the owner: it queued in the sender's memory (`pending`, an unbounded buffer) 10.9 MB for 10000 frames of 1 KB over a 256 KiB ring. Coalescing before the send cut the frames from 10000 to 837 and the queue to 0.34 MB (a full dirty set of 300 keys is about 300 KB), and the owner's time to issue the burst from 59 ms to 12 ms.
- Cells have no backlog: a slow reader costs nothing to the owner and sees the latest state on its next poll.
- JSON against CBOR for the frame: no difference worth saying at 1 KB or below (a few hundred nanoseconds); at 64 KB CBOR encodes in about a third of the time and decodes in about 60 percent of it. `Shm` carries JSON text only; a CBOR frame on the ring is not built and was not measured end to end.

## Caveats and artifacts (read before using a number)

- The machine was busy (load 5 to 13); one run per case for `codec` and `burst`, two for `lat` and `thr`. No confidence intervals.
- Microsecond clock: the 1 us median of the 16 B cell latency is at the resolution of the stamp; it includes the owner's `put`.
- The burst's "reader has the final state" times (12.6 s, 1.05 s) are set by the reader's artificial 1 ms sleep per frame (about 1.25 ms in practice): they are about proportional to the FRAMES the reader must read (10001 against 838), not a speed of the transport. The cells' 22.6 ms is 18 polls of that sleep.
- The latency readers busy-spin (a core each); the cells reader polls one key (a real reader watches many). The throughput cells reader polls one "done" key and then checks the 64 keys; the events reader decodes every frame but applies none to a replica.
- Not measured: a real peer workload (the reactor's windows), several subscribers or peers at once, the CPU a polling reader burns, the memory of a reader's replica, a replica's cost to apply events, Linux, other ring sizes, a reconnect and resync (events would need a replay of current values; not built here).
