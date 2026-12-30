# graphlink-sql

The queries of one SQLite file as a graph on a GraphLink seat, joined over shared memory. The peer EXPOSES the graph; the seat EDITS it; the peer makes the world match (docs/entity-api.md in membrane). There is no run verb.

`graphlink-sql serve --db <file> [--mode ro|rw] [--busy-timeout-ms <n>] [--cache-statements <n>] --peer <name> ...` owns a namespace (`sql` by default) over ONE database file. `--mode` is `ro` (the default, as `SqlSource` had it: the file is opened with the immutable URI, so SQLite writes nothing and takes no lock; the file must not change while the peer runs) or `rw` (read-write, an existing file).

A query is the entity `sql::Query:<name>`:

- **Run** a statement by creating `sql::Query:<name>` with `{sql, params, max_rows}`: `sql` is ONE statement with `?` for each argument; `params` is a list bound to the `?` and never spliced into the text (a list or dict inside it goes in as JSON text); `max_rows` is optional (whole number, 0 or more; left out: every row). Creating it runs it.
- **Read the result** from props of the same entity: `status` (`ok` or `error`), `columns` (the column names), `rows` (a list of dicts; a BLOB reads as null), `rows_affected` (changes made by a statement that writes, else 0), `truncated` (true when `max_rows` cut the rows), `error` (SQLite's words, or why the run was refused), `started`, `finished` (epoch seconds), `ms`, `prepared` and `reused` (how many statements this peer has parsed and how many it has run from its statement cache so far, as the engine's receipt counted them). The result is read when `status` is there: a query that is still running shows only what was asked. The entity also shows `sql`, `params`, `max_rows`.
- **Made by one create or by prop writes.** A query is made by one create with its props, or by writing `sql`, `params` and `max_rows` one by one (the seat's door, `entity_create`, does that): then it runs once, on the first turn in which no write to it arrived. A missing `sql` is then the entity's `status` `error`, as a refusal cannot be said any more. The seat now sends the writes of one setter run as ONE batch (`wr` with `writes`, docs/frames.md): they arrive in the same turn, so the entity is made once, with all of them, and the peer answers ONE receipt; a refused write refuses the whole batch and the entity it began is not made (an entity already made keeps the writes applied before the refusal).
- **Run again** by deleting the entity and creating it again. Deleting an entity removes it from the graph and changes nothing in the database.
- Anything else written to a query is refused. 
Every flag but `--peer` has a default; a flag given beats it. The defaults are the seat wizard's, so a seat that declares the peer with its defaults needs no number here.

| flag | default | why |
|---|---|---|
| `--ns` | the peer's own name | the namespace |
| `--queue-bytes` `--window` `--stall-s` `--reassembly-bytes` | none | the four numbers of protocol v2 (docs/events-v2.md): the owner's, required, no default |
| `--nap-ms` | 500 | the loop's nap |
| `--queue-bytes --window --stall-s --reassembly-bytes` | none (all four or none) | without them the link is version 1; the v2 limits are the owner's |
| `--token-file` | none | no token, no grants |
| `--db` | `:memory:` | no file named: a database that lives as long as the peer (name a file for a real one) |
| `--mode` | `ro` | read only, as `SqlSource` had it; `rw` is the owner's opt-in |


The peer keeps ONE connection to the file, on its own worker thread, with a statement cache: a statement text is parsed once and reused (`prepared`, `reused`). Queries run on that thread one after the other, in the order they were created, so a long query does not hold the peer's turn (the graph, the other peers' reads and the seat's writes go on) and does not run beside another one on the same connection.

**No limit unless the owner sets one.** `--busy-timeout-ms <n>` (how long SQLite waits on a lock before a run fails): left out, it waits until the lock is free. `--cache-statements <n>` (how many statement texts the cache holds; the least recently used goes first): left out, the cache keeps every text. `max_rows` of a query is the query's own opt-in cap.

Left out: cliffvm's `Store.run` writes the seat's OWN store through the engine's handle; that store is the seat's memory, not ground a peer represents, so it is not a peer's graph (and `SqlQuery` refuses it as a source for the same reason).

Tests: `tests/queries.rs` (a fake seat, a temp SQLite file).
