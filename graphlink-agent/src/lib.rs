//! graphlink-agent: coding agents (Claude Code, opencode) as entities of a GraphLink seat over shared memory. The program owns a namespace (`agent` by default); the agents it runs, their chats and
//! their messages are entities, and a write to an agent starts a turn, sends a follow-up or stops one. Sans-I/O like the rest of the workspace: the program owns the thread and calls `tick`.
pub mod runner;
pub mod agents;
pub mod bridge;
pub mod cli;
pub mod peer;
pub mod serve;
