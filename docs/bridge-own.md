# graphlink-bridge own: a shared-memory peer on a machine with no seat

Peers are shared-memory programs; a bridge joins two machines (`peers on different machines use bridges, not TCP of their own`). `graphlink-bridge connect` is the seat's side. `graphlink-bridge own` is the peer's side: where no seat runs, it makes the rings as a seat does (`/gl-<name>-ctl` with `--ring` bytes), listens like `listen` (`--allow-remote` with `--secret-file`, `--tls-dir`, `--tls-san`) and says the peer's namespace `--ns` to the remote. An unmodified peer attaches with the same numbers and makes `/gl-<name>-pc`; it needs no `--listen`. The bridge must be started first: it makes the regions the peer attaches to, and it ends when the peer's end of the rings goes.

The Mac's 35B for a Legion seat (the numbers are those of the Mac seat's own `membrama` peer, `start_head.py`; the paths are placeholders; **not run against the real `membrama`**, and whether `membrama` wants `--token-file` here is not known):

```
graphlink-bridge own <the Mac's LAN address>:7013 --peer mac-35b --ns mac-35b --ring 262144 --queue-bytes 1048576 --window 64 --stall-s 600 --reassembly-bytes 1099511627776 \
  --allow-remote --secret-file <file> --tls-dir <dir> --tls-san <name>
membrama serve --peer mac-35b --ns mac-35b --model <the 35B gguf> --n-ctx 16384 --queue-bytes 1048576 --window 64 --stall-s 600 --reassembly-bytes 1099511627776 \
  --bank-cap 1048576 --max-banks 0 --die-with-parent
```

**A failed `accept` does not end a bridge that listens (in progress, branch `main`, not released).** On macOS a client that resets before the bridge accepts it makes `accept` (or the options set on the new socket) fail with `Invalid argument`, and the bridge ended on it (`accept: Invalid argument`) with its 19 GB peer still running. A failed accept is written once (the same message is not written again) and the bridge accepts the next client; it ends only with its peer's rings (`own`) or when it is told to.

The Legion's `graphlink-bridge connect <the Mac's address>:7013 --peer mac-35b ...` reaches `own` as it reaches any remote owner. **`own` serves one remote after another:** when the remote goes (the seat on the other machine restarts) the bridge does not tell the peer "the remote went" and does not end: the peer's link and the rings stay as they are, the bridge listens again, and the next remote (the same namespace; another one is dropped) is served. What the gone remote exported is told `gone` to the peer as the remote goes (a seat that died without retiring its nodes leaves none behind), and the new remote is given everything the peer exports as its first round. `listen` ends with its remote. Built: `graphlink-bridge/tests/own.rs`, `graphlink-bridge/tests/relay_v2.rs` (a run of request nodes made and retired far beyond any table size).
