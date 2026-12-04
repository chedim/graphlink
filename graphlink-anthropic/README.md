# graphlink-anthropic

The Anthropic Messages API, called directly (no `claude` CLI), as a model backend of a GraphLink seat. It joins the seat over shared memory as an ordinary peer, the way a local model peer does, and answers the seat's chat requests: request, tool, turn, response. There is no loop of its own.

```
ANTHROPIC_API_KEY=... graphlink-anthropic serve --peer <name> --ns <namespace> --curl-bin <path> --base-url <url> --model <name> \
    --max-tokens <n> --anthropic-version <v> --key-env <VAR> \
    --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> --term-wait-ms <n> \
    [--token-file <path>] [--die-with-parent]
```

Every option and number is the owner's and has no default (`--max-tokens` is required by the API on every call). The numbers of the regions must equal what the seat's `peers` fact declares. The full page, what is verified and what is not: [docs/anthropic-peer.md](../docs/anthropic-peer.md).

**The key** is never an option: `--key-env` names the environment variable of this process that holds it. It reaches `curl` on its standard input, never on its command line; it is masked in error replies.

**Not verified:** nothing here has run against the real API; the tests use a fake server on 127.0.0.1 (and the machine's real `curl`).

Part of [GraphLink](https://github.com/chedim/graphlink). MIT licensed.

## Protocol v2 (opt-in, `docs/events-v2.md`)

Give the peer the four numbers of the link and it lists version 2 in its hello: `--queue-bytes <n>` (the bytes the ring may hold unsent before it stops encoding changes; they stay coalesced), `--window <n>` (the most unacknowledged nonempty frames; ACK-only frames do not count), `--stall-s <seconds>` (a seat that acknowledges no additional nonempty frames for that long while any remain outstanding is dropped as `overloaded` and the peer ends, so the seat that supervises it starts it again), `--reassembly-bytes <n>` (the most bytes of the seat's chunked values not yet whole). **All four or none**: none given is version 1 only, exactly as before; some but not all is an error naming the first missing one; there is no default for any of them (they are the owner's numbers). On a link that agrees version 2 the peer publishes what it owns as coalesced `val` events, only for what the seat subscribed to, reads what the seat sends from a replica, and acknowledges the frames it takes even when it has nothing to say; it makes no cell for the seat, and the seat's cell table is not needed (the peer attaches it only if the seat made it). Against a seat that speaks only version 1 the same peer falls back to the cell table. The code is `graphlink-shm/src/v2.rs` (`Side`), shared by every peer. Tests: `tests/peer_v2.rs`.
