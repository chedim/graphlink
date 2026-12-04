# graphlink-openai

Any OpenAI-compatible chat completions server (`<base-url>/chat/completions`) as a model backend of a GraphLink seat. It joins the seat over shared memory as an ordinary peer, the way a local model peer does, and answers the seat's chat requests: request, tool, turn, response. There is no loop of its own. The call is made by the system `curl` (no HTTP library).

```
graphlink-openai serve --peer <name> --ns <namespace> --curl-bin <path> --base-url <url> --model <name> [--key-env <VAR>] \
    --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> --term-wait-ms <n> \
    [--token-file <path>] [--die-with-parent]
```

Every number is the owner's and has no default; `--curl-bin`, `--base-url`, `--model`, `--peer` and `--ns` are required too. The numbers of the regions must equal what the seat's `peers` fact declares. The full page, what is verified and what is not: [docs/openai-peer.md](../docs/openai-peer.md).

**Authentication.** The API key is read from the environment variable that `--key-env` names (never an option, never in a cell, argv or log; `curl` gets it on its stdin); `serve` refuses to start when the variable is not set. Without `--key-env` no `Authorization` header is sent, for a server that wants none.

**Not verified:** nothing here has run against a real OpenAI-compatible server; the tests use a fake one.

Part of [GraphLink](https://github.com/chedim/graphlink). MIT licensed.

## Protocol v2 (opt-in, `docs/events-v2.md`)

Give the peer the four numbers of the link and it lists version 2 in its hello: `--queue-bytes <n>` (the bytes the ring may hold unsent before it stops encoding changes; they stay coalesced), `--window <n>` (the most unacknowledged nonempty frames; ACK-only frames do not count), `--stall-s <seconds>` (a seat that acknowledges no additional nonempty frames for that long while any remain outstanding is dropped as `overloaded` and the peer ends, so the seat that supervises it starts it again), `--reassembly-bytes <n>` (the most bytes of the seat's chunked values not yet whole). **All four or none**: none given is version 1 only, exactly as before; some but not all is an error naming the first missing one; there is no default for any of them (they are the owner's numbers). On a link that agrees version 2 the peer publishes what it owns as coalesced `val` events, only for what the seat subscribed to, reads what the seat sends from a replica, and acknowledges the frames it takes even when it has nothing to say; it makes no cell for the seat, and the seat's cell table is not needed (the peer attaches it only if the seat made it). Against a seat that speaks only version 1 the same peer falls back to the cell table. The code is `graphlink-shm/src/v2.rs` (`Side`), shared by every peer. Tests: `tests/peer_v2.rs`.
