# graphlink-os

A reactive window of a host's OS (read-only, except its one open shell) onto a GraphLink seat, joined over shared memory.

`graphlink-os serve` attaches the regions a seat made (the same rig as `graphlink-claude`, `graphlink-openai` and `graphlink-store-bridge`) and owns a namespace
(`os` by default). It maps what the host is now — the host itself, its CPUs, memory, mounts (filesystems), network interfaces and processes — into one entity per
observed thing, and publishes only what changed (an unchanged cell keeps its revision); a thing that is gone is retired. It never reads the seat and refuses its
writes, except `Shell:main.cmd`: the host's ONE long-lived `bash` (state kept between lines, opened again by the next write if it died), whose answers are published as `Shell:main.done` (one cell: `{id, seq, out, err, rc}` of the line that last finished), mirrored for a reader's eye on `.out/.err/.rc`, and `.alive`.
`.cmd` is a text, or `{id, text}`: the `id` comes back on `done`, so a writer finds ITS line's answer. Each line is followed by markers the shell prints itself, so what is between two markers is that line's output and nothing else;
the line runs in a brace group with its input from `/dev/null` (state stays; a `cat` cannot eat the next line), and a line that does not `bash -n` parse is answered (rc 2, the parser's words) and never sent. A shell that ends answers the line that was running (its output so far, the shell's exit code) and is opened again by the next write.
`seq` starts at the wall clock in milliseconds, so it keeps growing across a restart of the peer. A writer sends its next line after it has seen its last answer (the cell holds the latest only). `--shell-cap <bytes>` (the owner's number, no default) is the most one line's stdout, and its stderr, may publish: longer is cut in the middle and says so. A line's background jobs (`cmd &`) are WAITED FOR before the line is answered, so a line cannot leave a process running untracked. `--line-timeout-s <seconds>` (60 by default) is how long one line may run: a line past it has its processes signalled (never the shell itself), so it ends and is answered with what it said, instead of the seat waiting for ever.
Not built: partial output of a line that is still running.

```
graphlink-os serve --peer os --ns os.laptop \
  --slots 8192 --key-cap 128 --val-cap 4096 --epoch 1 --spins 1000000 --depth 32 --nap-ms 1000
```

The namespace defaults to a **per-host** one (`os.<host>`): ownership is by namespace prefix, so several instances — on several machines — must own different
namespaces, and every id is built as `<ns>::<Class>:<key>`. See `docs/osgraph.md` in the babyseat repo for the design, the entity model and what is not built.

## Protocol v2 (opt-in, `docs/events-v2.md`)

Give the peer the four numbers of the link and it lists version 2 in its hello: `--queue-bytes <n>` (the bytes the ring may hold unsent before it stops encoding changes; they stay coalesced), `--window <n>` (the most unacknowledged nonempty frames; ACK-only frames do not count), `--stall-s <seconds>` (a seat that acknowledges no additional nonempty frames for that long while any remain outstanding is dropped as `overloaded` and the peer ends, so the seat that supervises it starts it again), `--reassembly-bytes <n>` (the most bytes of the seat's chunked values not yet whole). **All four or none**: none given is version 1 only, exactly as before; some but not all is an error naming the first missing one; there is no default for any of them (they are the owner's numbers). On a link that agrees version 2 the peer publishes what it owns as coalesced `val` events, only for what the seat subscribed to, reads what the seat sends from a replica, and acknowledges the frames it takes even when it has nothing to say; it makes no cell for the seat, and the seat's cell table is not needed (the peer attaches it only if the seat made it). Against a seat that speaks only version 1 the same peer falls back to the cell table. The code is `graphlink-shm/src/v2.rs` (`Side`), shared by every peer. Tests: `tests/peer_v2.rs`.
