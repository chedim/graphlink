//! graphlink-cron: the timers as a graph on a GraphLink seat over shared memory (README.md, docs/entity-api.md in membrane).
//! The peer exposes `<ns>::Cron:<name>`; the seat edits the graph (create with `at`, write `at`, delete); the peer arms, disarms and fires the timers, and the graph shows what happened.
//! Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick`.
pub mod bridge;
pub mod cli;
pub mod peer;
pub mod serve;
