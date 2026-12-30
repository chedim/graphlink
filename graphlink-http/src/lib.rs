//! graphlink-http: outbound HTTP requests as a graph on a GraphLink seat over shared memory (README.md, docs/entity-api.md in membrane).
//! The peer exposes `<ns>::Fetch:<name>` (creating one makes the request, and the response is read from its props) and `<ns>::Query:<name>` (a web search). Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick`.
pub mod bridge;
pub mod cli;
pub mod client;
pub mod peer;
pub mod search;
pub mod serve;
