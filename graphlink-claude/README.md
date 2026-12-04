# graphlink-claude

Claude Code (the `claude` CLI in print mode, `-p`) as a model backend of a GraphLink seat. It joins the seat over shared memory as an ordinary peer, the way a local model peer does, and answers the seat's chat requests: request, tool, turn, response. There is no loop of its own.

```
graphlink-claude serve --peer <name> --ns <namespace> --claude-bin <path> --model <alias> \
    --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> --term-wait-ms <n> \
    [--auth api_key|login] [--token-file <path>] [--die-with-parent]
graphlink-claude mcp --socket <path>        # spawned by Claude Code, not by hand
```

It publishes the models it serves on `<ns>::Models:main` (`names`: `claude`, `sonnet`, `opus`, `haiku`; `backend`: `claude-peer`), and runs each request with the model the request names (`membrane::LlmRequest:<rid>.model`; none or `claude` is `--model`). Every number is the owner's and has no default; `--model`, `--claude-bin`, `--peer` and `--ns` are required too. The numbers of the regions must equal what the seat's `peers` fact declares. The full page, what is verified and what is not: [docs/claude-peer.md](../docs/claude-peer.md).

**Authentication.** The API key is the environment variable `ANTHROPIC_API_KEY` of this process (never an option, never in a cell, argv or log); without it `serve` refuses to start. The CLI's own login is used only with `--auth login`, never chosen silently.

**Not verified:** nothing here has run against a real `claude`; the tests use a fake one (`tests/fake_claude.py`).

Part of [GraphLink](https://github.com/chedim/graphlink). MIT licensed.

## Protocol v2 (opt-in, `docs/events-v2.md`)

Give the peer the four numbers of the link and it lists version 2 in its hello: `--queue-bytes <n>` (the bytes the ring may hold unsent before it stops encoding changes; they stay coalesced), `--window <n>` (the most unacknowledged nonempty frames; ACK-only frames do not count), `--stall-s <seconds>` (a seat that acknowledges no additional nonempty frames for that long while any remain outstanding is dropped as `overloaded` and the peer ends, so the seat that supervises it starts it again), `--reassembly-bytes <n>` (the most bytes of the seat's chunked values not yet whole). **All four or none**: none given is version 1 only, exactly as before; some but not all is an error naming the first missing one; there is no default for any of them (they are the owner's numbers). On a link that agrees version 2 the peer publishes what it owns as coalesced `val` events, only for what the seat subscribed to, reads what the seat sends from a replica, and acknowledges the frames it takes even when it has nothing to say; it makes no cell for the seat, and the seat's cell table is not needed (the peer attaches it only if the seat made it). Against a seat that speaks only version 1 the same peer falls back to the cell table. The code is `graphlink-shm/src/v2.rs` (`Side`), shared by every peer. Tests: `tests/peer_v2.rs`.
