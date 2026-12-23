# graphlink-sql

The queries of one SQLite file as a graph on a GraphLink seat, joined over shared memory. The peer EXPOSES the graph; the seat EDITS it; the peer makes the world match (docs/entity-api.md in membrane). There is no run verb.

`graphlink-sql serve --db <file> [--mode ro|rw] --peer <name> ...` owns a namespace (`sql` by default) over ONE database file. `--mode` is `ro` (the default, as `SqlSource` had it: the file is opened with the immutable URI, so SQLite writes nothing and takes no lock; the file must not change while the peer runs) or `rw` (read-write, an existing file).

A query is the entity `sql::Query:<name>`:

- **Run** a statement by creating `sql::Query:<name>` with `{sql, params, max_rows}`: `sql` is ONE statement with `?` for each argument; `params` is a list bound to the `?` and never spliced into the text (a list or dict inside it goes in as JSON text); `max_rows` is optional (whole number, 0 or more; left out: every row). Creating it runs it.
- **Read the result** from props of the same entity: `status` (`ok` or `error`), `columns` (the column names), `rows` (a list of dicts; a BLOB reads as null), `rows_affected` (changes made by a statement that writes, else 0), `truncated` (true when `max_rows` cut the rows), `error` (SQLite's words, or why the run was refused), `started`, `finished` (epoch seconds), `ms`. The entity also shows `sql`, `params`, `max_rows`.
- **Run again** by deleting the entity and creating it again. Deleting an entity removes it from the graph and changes nothing in the database.
- Anything else written to a query is refused. The region numbers and `--db` are the owner's: none has a default (`--mode` has the one `SqlSource` had).

A run is made inside the peer's turn: a long query holds that turn. The run-time statement cache of the driver is not kept: each run prepares its statement.

Left out: cliffvm's `Store.run` writes the seat's OWN store through the engine's handle; that store is the seat's memory, not ground a peer represents, so it is not a peer's graph (and `SqlQuery` refuses it as a source for the same reason).

Tests: `tests/queries.rs` (a fake seat, a temp SQLite file).
