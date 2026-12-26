# graphlink-bridge

TCP outward, shared memory inward. It joins a program that has no socket (a GraphLink seat) to a remote peer: to the seat the bridge is an ordinary local peer; to the remote it is a TCP peer.

```
graphlink-bridge connect <addr> --peer <name> --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>
graphlink-bridge listen  <addr> ...the same... [--allow-remote]
graphlink-bridge own     <addr> --peer <name> --ns <ns> --ring <bytes> ...the same numbers... [--allow-remote]
```

- **`--peer <name>`** is the peer the seat declared: the seat makes `/gl-<name>-ctl` (the control rings, the only region of a link). The four numbers of protocol v2 (docs/events-v2.md) are the owner's; there are no defaults, and a bridge speaks version 2 only.
- The bridge is a relay of events: what one end exports (`val`, `end`, `chunk`) is kept in a replica and sent on to the other end as coalesced rounds under that end's own queue bound and window; what the seat or the remote asks (`wr`, `res`, `page`) is passed on; a `wr` from the remote reaches the seat when its id is under the seat's namespace or is bare (a bare id is the seat's own), and a foreign id is refused. A node outside the remote's namespace is dropped both ways. No table, so no slot count: a run of nodes made and retired as long as the bridge lives never fills anything.
- **`--seat-name <name>`**: what the seat is called across the link, for two seats that are both `membrane`.
- **Tokens:** `--token-file` (put in the hello to the seat), `--remote-token-file` (put in the hello to the remote), `--secret-file` (check every remote's hello; required with `--allow-remote`).
- **Routing (`connect` only):** `--seek <ns> --seek-ttl <n>` points the bridge at a **router** instead of the owner. Its hello asks the router to front the namespace `ns` (protocol 3 `seek`); the router forwards to the owner, directly or through another router, and the bridge learns that namespace as the remote's. A seat that reads `ns::...` then gets the owner's values through the router, with nothing in the graph knowing a router was involved.
- **`own` (the other way round): a shared-memory peer on a machine with no seat.** The bridge makes the rings the way a seat does (`/gl-<name>-ctl` with `--ring` bytes) and listens on `<addr>` (a loopback address unless `--allow-remote`, which needs `--secret-file`; `--tls-dir` as `listen`). A peer started with `serve --peer <name> --ns <ns> ...` and the four v2 options attaches to them. To the peer the bridge is the seat; to the remote (a `connect` bridge in front of a seat, or any link client) it is the peer's namespace `--ns`: the peer's exports reach the remote as rounds of `val`s and the remote's exports reach the peer the same way; the remote's `wr` of the peer's nodes goes to the peer. The peer needs no TCP of its own. `--ns`, `--ring` and the four numbers are the owner's: no defaults; `--seat-name`, `--seek`, `--token-file`, `--remote-token-file`, `--tls-cert` and `--tls-name` are refused with `own`; `--seat-name` is not built for version 2 (refused with every command). Not run against the real `membrama` yet (the tests play the peer).
- **TLS:** `listen --tls-dir <dir>` makes a self-signed certificate once; `connect --tls-cert <file>` trusts exactly that file.
- **`--die-with-parent`** ends the bridge with the process that supervises it (named by `GRAPHLINK_PARENT`).

The program is also a library (`graphlink_bridge::run()`), so a host can ship the same binary. Part of [GraphLink](https://github.com/chedim/graphlink). MIT licensed.
