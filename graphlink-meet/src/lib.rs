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
    /// the source Chrome records from (`--mic-source`, a virtual microphone's `source`): sets PULSE_SOURCE in Chrome's environment and allows `unmute`/`mute`
    pub mic_source: Option<String>,
    /// the sink Chrome plays to (`--speaker-sink`, a virtual speaker's `sink`): sets PULSE_SINK in Chrome's environment
    pub speaker_sink: Option<String>,
    /// keep only the last n captions and the last n messages (`--keep`); None keeps all
    pub keep: Option<usize>,
    /// one more origin (scheme://host:port) whose meeting links are accepted besides https://meet.google.com: the tests' fake meeting
    pub also_allow: Option<String>,
}

impl Config {
    /// What Chrome is started with besides its own: the two sound devices in ITS environment only, and the flag that accepts the media-permission prompt (so none blocks the join). Nothing when the owner gave neither.
    pub fn browser_launch(&self) -> (Vec<(String, String)>, Vec<String>) {
        let mut env = vec![];
        if let Some(s) = &self.mic_source { env.push(("PULSE_SOURCE".to_string(), s.clone())); }
        if let Some(s) = &self.speaker_sink { env.push(("PULSE_SINK".to_string(), s.clone())); }
        let args = if env.is_empty() { vec![] } else { vec!["--use-fake-ui-for-media-stream".to_string()] };
        (env, args)
    }
}

#[cfg(test)]
mod tests {
    use super::Config;
    #[test]
    fn the_launch_has_the_devices_and_the_permission_flag_only_when_the_owner_gave_them() {
        assert_eq!(Config::default().browser_launch(), (vec![], vec![]));
        let c = Config { mic_source: Some("m".into()), speaker_sink: Some("s".into()), ..Config::default() };
        assert_eq!(c.browser_launch(), (vec![("PULSE_SOURCE".into(), "m".into()), ("PULSE_SINK".into(), "s".into())], vec!["--use-fake-ui-for-media-stream".into()]));
        let only = Config { speaker_sink: Some("s".into()), ..Config::default() };
        assert_eq!(only.browser_launch().0, vec![("PULSE_SINK".to_string(), "s".to_string())]);
    }
}
