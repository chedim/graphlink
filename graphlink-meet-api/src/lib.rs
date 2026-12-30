//! graphlink-meet-api: the Google Meet REST API (v2) as a graph on a GraphLink seat over shared memory (README.md, docs/meet-api.md).
//! The peer exposes `<ns>::Space:<key>`, `<ns>::Search:<key>`, `<ns>::Conference:<id>` and `<ns>::Transcript:<id>`. Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick`.
pub mod bridge;
pub mod cli;
pub mod google;
pub mod peer;
pub mod serve;
