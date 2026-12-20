//! graphlink-lsp: language servers as a GraphLink peer (docs/lsp.md). It runs the servers as child processes, speaks LSP to them over stdio, and publishes what they know about the files the seat
//! watches (diagnostics, the outline) as entities of its namespace. The peer plumbing (the rings, the cells, the diff of nodes) is graphlink-os's: this crate only adds what a language server is.
pub mod bridge;
pub mod cli;
pub mod docs;
pub mod rpc;
pub mod serve;
pub mod server;
