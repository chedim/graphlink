//! graphlink-os: a read-only, reactive window of a host's OS onto a GraphLink seat over shared memory (docs/osgraph.md).
//! The program owns a namespace (`os` by default) and publishes one entity per observed thing: the host, its CPUs, memory, mounts, network interfaces and processes.
//! It observes, DIFFS (only what changed is written, an unchanged cell keeps its revision) and retires what is gone; it never reads the seat and refuses its writes (read-only).
//! Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick` (packs/graphlink-store-bridge and graphlink-claude do the same; this crate copies their peer plumbing).
pub mod bridge;
pub mod cli;
pub mod observe;
pub mod os;
pub mod peer;
pub mod serve;
pub mod shell;
