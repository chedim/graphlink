//! graphlink-render: scenes (2D and 3D) as a graph on a GraphLink seat over shared memory (README.md, docs/graphlink-render.md).
//! The peer exposes `<ns>::Surface:<name>`, `Camera`, `Node`, `Pick` and `Frame`; the seat edits the graph, the peer maps the entities onto a renderer library (`draw`: euc) and answers.
//! Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick`.
pub mod b64;
pub mod bridge;
pub mod cli;
pub mod draw;
pub mod peer;
pub mod serve;
pub mod window;
