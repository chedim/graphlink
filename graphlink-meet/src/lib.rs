//! graphlink-meet: a Google Meet participant as a graph on a GraphLink seat over shared memory (README.md, docs/meet-peer.md).
//! The peer exposes `<ns>::Meeting:<key>` (the seat writes `url` and `name`; status, participants, live captions and chat messages are read from its props) and the acts `Meeting:<key>:say|leave:<n>`.
//! Chrome is graphlink-browser's (`Host`, `eval`, the browser lookup); everything that knows Meet's page is `dom.js`.
pub mod bridge;
pub mod cli;
pub mod lines;
pub mod serve;
pub mod session;
pub use graphlink_shm::peer::Peer;

/// What the owner decides about the peer's browser and its lists.
#[derive(Clone, Debug, Default)]
pub struct Config {
    /// the browser binary (`--chrome`); None finds one
    pub chrome: Option<String>,
    /// a Chrome user-data directory, so the operator's sign-in persists (`--profile`)
    pub profile: Option<String>,
    /// show the window (`--headed`)
    pub headed: bool,
    /// keep only the last n captions and the last n messages (`--keep`); None keeps all
    pub keep: Option<usize>,
    /// one more origin (scheme://host:port) whose meeting links are accepted besides https://meet.google.com: the tests' fake meeting
    pub also_allow: Option<String>,
}
