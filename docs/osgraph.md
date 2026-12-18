# graphlink-os: the host's OS as a read-only peer of a seat

`graphlink-os serve` is a program the seat starts from its `peers` fact. It owns a namespace and joins the seat the same way `graphlink-claude`, `graphlink-openai`
and `graphlink-store-bridge` do: the seat makes the control rings `/gl-<name>-ctl` and its cell table `/gl-<name>-sc`, the peer attaches both, makes its own table
`/gl-<name>-pc` and answers the seat's hello. From there the seat sees one entity per observed thing, as replicas of nodes this peer owns.

It is the "environment mapping" module: a seat keeps a persistent model of the machine it runs on instead of running one-shot commands for `ps`, `df`, `ifconfig`
and the like, over and over. It is a long-lived peer, not a pack, not a shell, not a Command loop; it never reads the seat and it refuses the seat's writes
(read-only) except one: `<ns>::Shell:main.cmd` runs a line in the peer's ONE long-lived `bash` (its cwd and variables persist; a shell that died is opened again by the next write), and `Shell:main.done` publishes what the line said (`{id, seq, out, err, rc}`, see `graphlink-os/README.md`), with `.out/.err/.rc/.alive` beside it.

## The entity model

Everything is `<ns>::<Class>:<key>`, one entity per observed thing, one cell per property:

| Class | Key | Props (besides the metadata) |
|---|---|---|
| `Host` | `main` | `hostname`, `sysname`, `release`, `version`, `machine`, `boot_time`, `uptime_s` |
| `Cpu` | `main` | `ncpu`, `logicalcpu`, `physicalcpu`, `brand`, `load_1`, `load_5`, `load_15` |
| `Memory` | `main` | `total_bytes`, `free_bytes`, `used_bytes`, `swap_total_bytes`, `swap_free_bytes` |
| `Mount` | the mount point, made id-safe (`/Volumes/Data` → `_Volumes_Data`) | `mount_point`, `device`, `fs_type`, `read_only`, `total_bytes`, `free_bytes` |
| `Net` | the interface name | `name`, `up`, `loopback`, `addr` (a list) |
| `Process` | `pid@start` (the start time in seconds) | `pid`, `ppid`, `uid`, `name`, `comm`, `start_time` |
| `Processes` | `all` | `count`, `capped`, `max` |
| `Source` | one per source (`host`, `cpu`, `memory`, `mounts`, `net`, `processes`) | `ok`, and `error` when it failed |

**Stable identities.** A thing's key is chosen so the seat can tell "the same thing" from "a new one": a mount by its mount point, an interface by its name, a
process by **pid + its start time** (a pid the kernel reuses is a different process, a different entity).

**Metadata.** Every node carries `observed_at` (the wall-clock seconds of the read) and `source` (`os:sysctl:host`, `os:getfsstat`, `os:libproc`, ...). A source
that cannot read its thing writes its `Source:<name>` node with `error`, and keeps it while the failure lasts — so the seat can tell "not observed yet" from
"observed and broken", and a broken reading is never silent.

## Reactive, by diff

Each turn the program reads its sources and the bridge writes **only what changed**: the peer keeps the value it last showed for every cell and skips a value that
is the same, so an unchanged cell keeps its revision. A node the sources no longer return (a process that ended, a mount that left) is **retired** — its cells
become `Gone` and their slots are reused once the seat has acknowledged. An empty change writes nothing; nothing is a "periodic full rewrite".

This first slice reads the sources on a bounded tick (the polling/reconciliation half of the contract). The type a source implements — `observe(ns, now) -> nodes`
— is the seam native OS events plug into: kqueue (`EVFILT_PROC`) for processes, `SystemConfiguration` for interfaces, and so on, so that a change wakes the peer
instead of the peer looking. That is the next step, not this one.

## Several machines

Ownership in GraphLink is by namespace prefix: an entity belongs to the VM whose namespace its id starts with. So two `graphlink-os` instances **must** own
different namespaces — otherwise both would claim `os::Host:main` and the seat could not tell the laptop from the desktop. The namespace defaults to a per-host
one, **`os.<host>`**, so running the program on two machines names them apart by itself (`os.laptop::Host:main`, `os.desktop::Host:main`). `--ns` overrides it;
the peer's `--peer` name must be unique per seat as well (it names the shared-memory regions). The same rule lets several instances run against one seat, each on
its own namespace.

## Command line

```
graphlink-os serve --peer <name> [--ns <namespace>] \
  --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> \
  --nap-ms <n> [--max-procs <n>] [--token-file <path>] [--die-with-parent]
```

The region numbers are the owner's and have no default (they must equal what the seat declared in its `peers` fact); the same is true of `graphlink-claude` and the
other peers. `--max-procs` (default 512) bounds the process collection: a host with more is capped, and the cap is reported on `Processes:all`.

## Tests

```
cargo test -p graphlink-os
```

`tests/observe.rs` drives a fake source through the peer's cells: a node is an entity with a cell per prop and its metadata, only what changed is rewritten, a node
that is gone is retired, and the seat cannot write (the refusal says `read-only`). `tests/os.rs` drives the real macOS sources: the host, CPU and memory are
mapped with sane values, at least the root filesystem and one interface are mapped, and processes carry a `pid@start` identity. No test starts a process.

## What is not built

- **Native events.** The sources poll on the tick; the `Source` trait is the seam for kqueue/`SystemConfiguration` (the "prefer events" half of the contract).
- **Actuation.** Read-only by design in this slice. A typed request (a `Request:<id>` entity, a result/receipt, separately granted capabilities) is the
  follow-up; dangerous backends stay disabled.
- **A Windows backend** (as for the shared-memory regions elsewhere in the workspace), and a fuller Linux backend; only macOS is the built platform, with a
  host-name-only fallback elsewhere.
- **Correlation** of an entity back to the process/mount that produced it beyond the id, and a `freshness`/staleness rule beyond `observed_at`. The operators are
  named in `docs/frames.md`'s spirit and are the operator's to decide.

## The peer pack

`pack/os.c1f` (in the crate, read by `graphlink_core::pack::parse_header`) is this peer's pack: `PACK os 1`, `NS os`, and one `EXPORT` line per class in the table above (`Host`, `Cpu`, `Memory`, `Mount`, `Net`, `Process`, `Processes`, `Source`, `About`, `Shell`). It imports nothing: it reads nothing of any seat. The `hello` carries its name, major and imports; a peer that imports it at another major fails the link (`graphlink-core`, `docs/frames.md`). The peer shows a seat ONLY the classes it exports; the rest of what it holds stays its own.
