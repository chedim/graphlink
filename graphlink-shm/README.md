# graphlink-shm

Shared memory for [GraphLink](https://github.com/chedim/graphlink) peers on one machine (Unix; no dependency besides `graphlink-core` and `serde_json`).

- **`Shm`** is a `Transport`: two single-producer rings in a named region, one per direction, carrying length-prefixed JSON frames with wrap-around. A sender keeps a pending queue (`flush`, `pending_bytes`), a closed flag says when an end is gone, and a corrupt ring is an error, not a crash.
- **`cells::Cells` and `cells::CellsReader`** are a table of values: one slot per `(id, prop)` key, a seqlock per slot, CBOR values. Only the owner writes; a reader maps the region read-only. Capacities (slots, key and value sizes) and the reader's spin and depth limits are numbers the caller gives: there are no defaults.
- **Regions are named, not paths** (`shm_open`): at most 31 bytes on macOS, so a name is short and unique. `remove_region` clears a name a dead creator left behind.
- **Android** has no `shm_open`: a region `/gl-x` is the file `gl-x` in the folder the environment variable `GRAPHLINK_SHM_DIR` names (the app's own folder; mode 0600, made new, mapped `MAP_SHARED`; it stays on disk until its creator drops it or `remove_region` runs). There is no default: every program of the device that shares regions is started with the same `GRAPHLINK_SHM_DIR`, and with it unset a region cannot be made or opened (the error names the variable).

```rust
use graphlink_shm::Shm;
use graphlink_core::transport::Transport;

// one program makes the region (and is dropped last), the other attaches by name
let mut a = Shm::create("/gl-demo-ctl", 4096).unwrap();
let mut b = Shm::attach("/gl-demo-ctl").unwrap();
// a.send(&frame) ... b.recv()
```

The layout is described in [docs/shared-memory.md](https://github.com/chedim/graphlink/blob/main/docs/shared-memory.md). MIT licensed.

## `v2::Side`: a peer's side of protocol v2

`graphlink_shm::v2` is the one copy of what a peer does on a v2 link (`docs/events-v2.md`): `Side::publish`/`retire` (the peer's entities, coalesced by the owner half of `graphlink-core`), `on_op` (the seat's `sub`/`unsub`/`resync` and its `val`s and `chunk`s), `read`/`scan` (the replica), `drive` (the frames the dirty set makes while the ring's queue is under the bound, an ack-only frame when frames were taken, the stall rule on a clock the caller gives). `V2Params::parse` reads the four command line options all or none. Tests: `tests/v2_side.rs`.
