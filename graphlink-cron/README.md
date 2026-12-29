# graphlink-cron

Timers as a graph on a GraphLink seat, joined over shared memory. The peer EXPOSES the graph; the seat EDITS it; the peer arms and fires the timers (docs/entity-api.md in membrane). It replaces the cliffvm driver verb `Cron.arm = {id, at}`; there is no arm verb.

`graphlink-cron serve --peer <name> ...` owns a namespace (`cron` by default). A timer is the entity `cron::Cron:<name>`. What the old driver took is all it takes: ONE epoch second, `at`, and it fires once (the schedule itself, `*/5 * * * *` or `@every 30s`, is the seat's `cron.c1f` pack: it writes the next `at` after each firing).

- **Arm** a timer by creating `cron::Cron:<name>` with `{at}` (epoch seconds, a number), or by writing `at` of the entity. A second write of `at` replaces the first and clears the last firing. An `at` already past fires at the next turn.
- **Disarm** a timer by writing `at` null, or by deleting the entity.
- **Read** what happened from the entity: `at` (what is armed for), `armed` (true until it fires), and the receipt the old driver gave, null until it has fired: `status` (`ok`), `rc` (0), `fired` (the epoch second of the turn that fired it; it may be later than `at`).
- **Help** is the entity `cron::About:main` (class About): `doc`, one line, and `text`, how a mind uses the peer (what a timer is, how to arm, re-arm and disarm it, what to read on it). The peer publishes it when it connects.
- The peer fires with the clock its program gives the bridge (`Bridge::tick(now)`): the seat's wall clock in `serve`, a number in a test. No thread waits, and a restart forgets the armed timers (the seat arms them again from its entities).

Every flag but `--peer` has a default; a flag given beats it. The defaults are the seat wizard's, so a seat that declares the peer with its defaults needs no number here.

| flag | default | why |
|---|---|---|
| `--ns` | the peer's own name | the namespace |
| `--queue-bytes` `--window` `--stall-s` `--reassembly-bytes` | none | the four numbers of protocol v2 (docs/events-v2.md): the owner's, required, no default |
| `--nap-ms` | 500 | the loop's nap |
| `--queue-bytes --window --stall-s --reassembly-bytes` | none (all four or none) | without them the link is version 1; the v2 limits are the owner's |
| `--token-file` | none | no token, no grants |


**What the seat's `cron.c1f` pack needs from this graph.** The pack plans the next `at` itself and the engine's `arm` took `{id, at}` and answered `{id, status, rc, at, fired}` once. Here the pack writes `at` of `cron::Cron:<name>` (null disarms) and reads the same entity: `at` is the slot it armed, `fired` is the clock of the turn that fired it, `status` and `rc` are the receipt. Nothing is lost except the echo of `id`: the arm's identity is its `at` (the pack's own id was `<eid>@<at>`), and a write of a new `at` clears the old firing, so a firing read after a re-arm is always of the `at` shown beside it. A restart forgets the armed timers, as the engine's did (the pack arms them again at boot). There is no limit of any kind to the number of timers or to how late a firing may be; the peer's turn (`--nap-ms`) is the resolution.

Tests: `tests/timers.rs` (a fake seat with an injected clock, the same rig as graphlink-fs).
