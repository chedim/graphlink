//! graphlink-sql: the queries of one SQLite file as a graph on a GraphLink seat over shared memory (README.md, docs/entity-api.md in membrane).
//! The peer exposes `<ns>::Query:<name>`; the seat creates one with its statement, the peer runs it against the file, and the result is read back as props of the same entity.
//! Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick`.
pub mod bridge;
pub mod cli;
pub mod peer;
pub mod serve;
