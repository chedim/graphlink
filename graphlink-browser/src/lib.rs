//! graphlink-browser: a real headless Chrome as a graph on a GraphLink seat over shared memory (README.md, docs/browser-peer.md).
//! The peer exposes `<ns>::Page:<key>` (a tab: the seat writes `url`, the page is read from its props) and the acts `Page:<key>:click|type|press|scroll:<n>`. Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick`.
pub mod bridge;
pub mod chrome;
pub mod cli;
pub mod page;
pub mod peer;
pub mod serve;
