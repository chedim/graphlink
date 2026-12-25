//! The speaker boundary (docs/speech-peer.md): one utterance at a time. The real one writes a wav and runs `aplay -D <device>`.
use crate::synth::Audio;

pub trait Player {
    /// Starts the speech at the clock `now` (epoch seconds). `Err` says why it could not.
    fn play(&mut self, audio: &Audio, now: f64) -> Result<(), String>;
    /// Whether what was started has ended by `now`.
    fn finished(&mut self, now: f64) -> bool;
    /// Why what ended did not go well (the device was busy), once; `None` when it went well.
    fn failure(&mut self) -> Option<String> { None }
    /// Ends what is playing at once.
    fn stop(&mut self);
}
