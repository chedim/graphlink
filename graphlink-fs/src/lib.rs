//! graphlink-fs: the files under one directory as a graph on a GraphLink seat over shared memory (README.md, docs/entity-api.md in membrane).
//! The peer exposes `<ns>::File:<path>`; the seat edits the graph (attach, write `content`, delete); the peer makes the disk match, and the graph follows the disk.
//! Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick`.
pub mod bridge;
pub mod cli;
pub mod git;
pub mod peer;
pub mod serve;
pub mod watch;
pub mod search;
