//! graphlink-os: a reactive window of a host's OS onto a GraphLink seat over shared memory (docs/osgraph.md).
//! The program owns a namespace (`os` by default) and publishes one entity per observed thing: the host, its CPUs, memory, mounts, network interfaces and processes.
//! It observes, DIFFS (only what changed is written, an unchanged cell keeps its revision) and retires what is gone. The observed Processes are read-only; a
//! `Process:<name>` is also writable (created, it starts a program as a child of the peer, its `command` a list of words -- no shell; its `parent` is the peer's process, read-only; a signal and an input are entities created on it; `Processes:running.members` is derived), so the seat edits the graph and the peer makes the host match.
//! Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick` (packs/graphlink-store-bridge and graphlink-claude do the same; this crate copies their peer plumbing).
pub mod bridge;
pub mod cli;
pub mod observe;
pub mod os;
pub mod peer;
pub mod proc;
pub mod serve;
