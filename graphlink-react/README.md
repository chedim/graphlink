# graphlink-react: the mind — a node that owns the React loop between a seat and a model

Status: **scaffold** (this crate is forked from `graphlink-openai`'s peer plumbing; the loop is the next slice). Not in any seat's `peers` fact yet.

The seat (the *world*) is the source of truth: a graph the model programs. `graphlink-react` is the **mind** — a GraphLink peer of the world that owns the loop the c1f pack `membrane/packs/react.c1f` runs today, but **out of the world's namespace**, so none of its bookkeeping (cursor, in-flight call, retries) ever enters the world's graph or its change feed.

## Where it sits

```
world seat (the graph)  ──link──▶  graphlink-react (the mind)  ──link──▶  graphlink-openai  ──▶  a model endpoint
  the domain, the packs             the loop + its own state                 the model call
```

- **Graph side**: a peer of the world (attached to the regions the seat makes, started from the world's `peers` fact, like `graphlink-os`). It reads what changed in the world and writes the model's output back (a forwarded write the world applies as its own).
- **Model side**: it drives a model module (`graphlink-openai`; it is that module's initiator — it creates the regions and starts it).
- **Its own state** (the cursor, the in-flight call, retries) lives on the node, in its own namespace — the "no leak" property the c1f pack cannot give.

## The loop (the next slice)

1. **Read the world's changes** since the cursor — the authored ones (outside + setter-origin; getter recomputes and `VIRTUAL` excluded), exposed over the link by the engine. Rendered as c1f: one absolute line per changed node.
2. **One call**: a bounded window (`max_n`/`max_c`, overflow told), a c1f-comment contract, no banner — the model is stateless and the mind graph is its memory.
3. **Write back**: the model's single `<run>` block, applied to the world through the world's peer clifflet runner (`membrane::Cliff:<ns>:<id>.code`), which is privileged — so the model may write any class, including `Pack:` (it can rewrite the seat's own behaviour).
4. **Advance the cursor**; retry on error / a call that never returns.

## What is built here

- the peer plumbing (attach, hello, sub/unsub, the cell table) — forked from `graphlink-openai`;
- `serve` (the program the world starts from its `peers` fact) and the CLI.

## What is not built

- the loop above (this crate's handler still carries the OpenAI request-answer behaviour and must be rewritten to the loop);
- the engine-side authored change feed over the link (`cliffvm`, the `reconcile`/0.5.1 line and on): the mind cannot read the world's *authored* changes over the link until that exists;
- the embedding of a cliffhanger VM in the mind (so the mind's own memory is itself a graph the model programs). This slice keeps the mind's state in the node.
