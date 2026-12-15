# graphlink-react: the mind — a node that owns the React loop between a seat and a model

Status: **built on branch `mind-as-peer`, unreleased** (forked from `graphlink-openai`'s peer plumbing). Declared in a seat's `peers` fact (see the membrane repository's docs/messenger.md).

The seat (the *world*) is the source of truth: a graph the model programs. `graphlink-react` is the **mind** — a GraphLink peer of the world that owns the loop the c1f pack `membrane/packs/react.c1f` runs today, but **out of the world's namespace**, so none of its bookkeeping (cursor, in-flight call, retries) ever enters the world's graph or its change feed.

## Where it sits

```
world seat (the graph)  ──link──▶  graphlink-react (the mind)  ──link──▶  graphlink-openai  ──▶  a model endpoint
  the domain, the packs             the loop + its own state                 the model call
```

- **Graph side**: a peer of the world (attached to the regions the seat makes, started from the world's `peers` fact, like `graphlink-os`). It reads what changed in the world and writes the model's output back (a forwarded write the world applies as its own).
- **Model side**: it drives a model module (`graphlink-openai`; it is that module's initiator — it creates the regions and starts it).
- **Its own state** (the cursor, the in-flight call, retries) lives on the node, in its own namespace — the "no leak" property the c1f pack cannot give.

## The loop (built; run against a scratch seat, not yet released)

1. **Read the world's changes** since the cursor: the authored ones (`Op::Changes`), filtered to what the mind subscribed to (the chat's messages, its own clifflets, and the two name sources). Rendered as c1f comments, one line per property.
2. **One call** when the window holds a fresh change (a person's message, or the shell's answer): a bounded window (`MAX_N`/`MAX_C`, overflow told), the reactor contract (`SYS` in `src/handler.rs`), no banner. A change with no person waiting wakes the mind at most once per **10 s (0.1 Hz batching)**; a person's message, a shell answer or a `<run>`/receipt answer calls at once. A message nobody has marked delivered is said again in every window (`STILL WAITING ...`) until the feed shows it delivered: a window that held only a shell answer and nothing of the question left the model nothing to answer.
3. **Write back**: every `<run>` block the reply holds goes to the seat's clifflet runner (as one program, in order) (`membrane::Cliff:<ns>:<id>.code`); the chat's answer is a new message (`<id>-r<n>`, `sent_by = 'reactor'`) and the person's message marked `delivered`.
4. **The shell**: `<sh>cmd</sh>` blocks (any number, run in order) go to the OS peer's ONE open shell, `<os>::Shell:main` (`graphlink-os`), by clifflets: one writes `.cmd = {'id': <ours>, 'text': <cmd>}`, others read `.done` and the OS peer's link until the answer with our id arrives. Each clifflet is retired when it has answered. The answer (exit code, stdout, stderr) goes into the next window once and is kept nowhere else. No timeout is chosen here: a peer that is not up, or a refused write, ends the command with the reason; a line that never ends is waited for (not built: interrupting it).
5. **Advance the cursor**; retry on error / a call that never returns (curl's own connect and max times).

The contract opens with the mind's **name**, read from the world each turn (so a rename needs no restart): `Setting:chat.name.value` when a person set it, else the seat's `seat_name` fact (`Boot:seat.seat_name`), else the default `Bob`. While the name is still `Bob` the mind is told to ask the person for a real one and to save it by writing `('Setting:chat.name').set` in a `<run>` block.

Every call is **doctrine, then banner, then changes**: the system message is the doctrine (the name + `SYS`), and the user message is the mind's **banner** (`Banner:admin:main.words`, what it left for itself, in `<banner>` tags) then, when the local mind left one, `<memory>` — that mind's window (`Window:main.summary`/`.recent`, babyseat `membrane/packs/window.c1f`, docs/two-minds.md) — followed by `<window>`, the changes since the last reply. The banner is a stored prop, so the mind reads it back each turn and can rewrite it (`('Banner:admin:main').words = '<...>'`) — that is its continuity.

What wakes the mind: a person's message (or a message it has not marked `delivered`), a `<sh>` shell answer, **its own `<run>` block's answer**, and a **receipt** a `File`, `Fetch`, `Command`, `Channel`, `SqlSource`/`SqlQuery` or `Cron` write leaves (`<verb>_result`) — those entities are subscribed with all props. The mind's own writes (a `link:<ns>` writer) do not wake it.

While the chat is quiet the mind writes the idle note to ONE entity, its own peer node `Vm:<ns>.lastchat` (overwritten each time, not a chat message): how many minutes since the person's last message — at **1 minute, then 5, then every 15** (5 + 15k). A new message from the person resets the schedule; the mind's own replies never do, so it cannot loop. A start over an already-quiet chat does not nudge.

`--os-ns <namespace>` names the OS peer (no default).

## What is built here

- the peer plumbing (attach, hello, sub/unsub, the cell table, reading the seat's cells);
- the loop above, `serve` (the program the world starts from its `peers` fact) and the CLI;
- tests: `tests/sh.rs` (the shell's state machine, sans-I/O), `tests/window.rs` (the window and the contract), `tests/name.rs` (the name in the prompt).

## What is not built

- interrupting a shell line that never ends; partial output of a line still running;
- retiring the clifflets of the model's own `<run>` blocks;
- the embedding of a cliffhanger VM in the mind (the mind's state is in the node).

## Protocol v2 (opt-in, `docs/events-v2.md`)

Give the peer the four numbers of the link and it lists version 2 in its hello: `--queue-bytes <n>` (the bytes the ring may hold unsent before it stops encoding changes; they stay coalesced), `--window <n>` (the most unacknowledged nonempty frames; ACK-only frames do not count), `--stall-s <seconds>` (a seat that acknowledges no additional nonempty frames for that long while any remain outstanding is dropped as `overloaded` and the peer ends, so the seat that supervises it starts it again), `--reassembly-bytes <n>` (the most bytes of the seat's chunked values not yet whole). **All four or none**: none given is version 1 only, exactly as before; some but not all is an error naming the first missing one; there is no default for any of them (they are the owner's numbers). On a link that agrees version 2 the peer publishes what it owns as coalesced `val` events, only for what the seat subscribed to, reads what the seat sends from a replica, and acknowledges the frames it takes even when it has nothing to say; it makes no cell for the seat, and the seat's cell table is not needed (the peer attaches it only if the seat made it). Against a seat that speaks only version 1 the same peer falls back to the cell table. The code is `graphlink-shm/src/v2.rs` (`Side`), shared by every peer. Tests: `tests/peer_v2.rs`.
