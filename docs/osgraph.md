# graphlink-os: the host's OS as a read-only peer of a seat

`graphlink-os serve` is a program the seat starts from its `peers` fact. It owns a namespace and joins the seat the same way `graphlink-claude`, `graphlink-openai`
and `graphlink-store-bridge` do: the seat makes the control rings `/gl-<name>-ctl`, the peer attaches them and answers the seat's hello (protocol v2: events over the rings,
no table). From there the seat sees one entity per observed thing, as replicas of nodes this peer owns.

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
| `Process` | `pid@start` (the start time in seconds since the epoch) | `pid`, `ppid`, `parent` (the id of the parent's Process entity, when observed too), `uid`, `name`, `comm`, `start_time` (macOS: libproc; Linux: `/proc/<pid>/stat` and `status`, the same props) |
| `Processes` | `all` | `count`, `capped`, `max` |
| `Processes` | `running` | `members`: derived, the keys of the programs this peer started plus the observed `pid@start` keys; a program is started by writing its own `Process.parent` (this peer's process entity); a write of `members` stays as the compatibility route (`graphlink-os/README.md`) |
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
  --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n> \
  --nap-ms <n> [--max-procs <n>] [--token-file <path>] [--die-with-parent]
```

Only `--peer` is required. The region numbers default to the seat wizard's (they must equal what the seat declared in its `peers` fact):

Every flag but `--peer` has a default; a flag given beats it. The defaults are the seat wizard's, so a seat that declares the peer with its defaults needs no number here.

| flag | default | why |
|---|---|---|
| `--ns` | the peer's own name | the namespace |
| `--queue-bytes` `--window` `--stall-s` `--reassembly-bytes` | none | the four numbers of protocol v2 (docs/events-v2.md): the owner's, required, no default |
| `--nap-ms` | 500 | the loop's nap |
| `--queue-bytes --window --stall-s --reassembly-bytes` | none (all four or none) | without them the link is version 1; the v2 limits are the owner's |
| `--token-file` | none | no token, no grants |

The limits (`--max-procs`, `--max-jobs`, `--out-cap`, `--run-timeout-s`, `--keep-finished-s`) stay opt-in: unset means no limit. `--max-procs` (default 512) bounds the process collection: a host with more is capped, and the cap is reported on `Processes:all`.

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
- **A Windows backend** (as for the shared-memory regions elsewhere in the workspace), and a fuller Linux backend: Linux maps the host name and the processes
  (`Process:<pid>@<start>`, `Processes:all`, read from `/proc`); the rest of the classes are macOS only.
- **Correlation** of an entity back to the process/mount that produced it beyond the id, and a `freshness`/staleness rule beyond `observed_at`. The operators are
  named in `docs/frames.md`'s spirit and are the operator's to decide.
