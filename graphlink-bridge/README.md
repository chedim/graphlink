# graphlink-bridge

TCP outward, shared memory inward. It joins a program that has no socket (a GraphLink seat) to a remote peer: to the seat the bridge is an ordinary local peer; to the remote it is a TCP peer.

```
graphlink-bridge connect <addr> --peer <name> --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n>
graphlink-bridge listen  <addr> ...the same... [--allow-remote]
graphlink-bridge own     <addr> --ns <ns> --ring <bytes> ...the same numbers... [--allow-remote]
```

- **`--peer <name>`** is the peer the seat declared: the seat makes `/gl-<name>-ctl` (control rings) and `/gl-<name>-sc` (its cell table); the bridge makes `/gl-<name>-pc` (the remote's values, as cells). The numbers are the owner's; there are no defaults.
- What the seat asks (`sub`, `unsub`, `read`, `query`, `wr`) goes to the remote; the remote's values become cells; receipts and pages come back over the rings. A node outside the remote's namespace is dropped both ways.
- **`--seat-name <name>`**: what the seat is called across the link, for two seats that are both `membrane`.
- **Tokens:** `--token-file` (put in the hello to the seat), `--remote-token-file` (put in the hello to the remote), `--secret-file` (check every remote's hello; required with `--allow-remote`).
- **Routing (`connect` only):** `--seek <ns> --seek-ttl <n>` points the bridge at a **router** instead of the owner. Its hello asks the router to front the namespace `ns` (protocol 3 `seek`); the router forwards to the owner, directly or through another router, and the bridge learns that namespace as the remote's. A seat that reads `ns::...` then gets the owner's values through the router, with nothing in the graph knowing a router was involved.
- **`own` (the other way round): a shared-memory peer on a machine with no seat.** The bridge makes the rings the way a seat does (`/gl-<name>-ctl` with `--ring` bytes, and `/gl-<name>-sc`, the cell table of the seat's values) and listens on `<addr>` (a loopback address unless `--allow-remote`, which needs `--secret-file`; `--tls-dir` as `listen`). An unmodified peer started with `serve --peer <name> --ns <ns> ...` and the same numbers attaches to them and makes `/gl-<name>-pc`. To the peer the bridge is the seat; to the remote (a `connect` bridge in front of a seat, or any link client) it is the peer's namespace `--ns`: the remote's `sub`, `read`, `query` and `wr` of the peer's nodes are answered from the peer's cells and the rings, and the peer's reads of the seat's nodes go to the remote, whose values become cells in `-sc`. The peer needs no TCP of its own. `--ns`, `--ring` and the numbers are the owner's: no defaults; `--seat-name`, `--seek`, `--token-file`, `--remote-token-file`, `--tls-cert` and `--tls-name` are refused with `own`. Not run against the real `membrama` yet (the tests play the peer).
- **TLS:** `listen --tls-dir <dir>` makes a self-signed certificate once; `connect --tls-cert <file>` trusts exactly that file.
- **`--die-with-parent`** ends the bridge with the process that supervises it (named by `GRAPHLINK_PARENT`).

The program is also a library (`graphlink_bridge::run()`), so a host can ship the same binary. Part of [GraphLink](https://github.com/chedim/graphlink). MIT licensed.
