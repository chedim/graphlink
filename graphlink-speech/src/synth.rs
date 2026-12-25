//! The engine boundary (docs/speech-peer.md): words and a voice in, speech out. The engines (Piper voices and Kokoro on ONNX Runtime, the robot voice `bit` made by `espeak-ng` as a separate process) are `Synth`s.

/// Mono speech: the samples (-1 to 1) and their rate in hertz.
#[derive(Clone, Debug, PartialEq)]
pub struct Audio { pub samples: Vec<f32>, pub rate: u32 }

impl Audio {
    pub fn duration_ms(&self) -> u64 { if self.rate == 0 { 0 } else { (self.samples.len() as u64 * 1000) / self.rate as u64 } }
}

pub trait Synth {
    /// The names of the voices this engine has.
    fn voices(&self) -> Vec<String>;
    /// The speech of `text` in `voice`. `rate` (speed) and `pitch` are ratios, 1 being the voice's own; `None` is the voice's own. `Err` says why not (a missing model file names the path).
    fn synth(&mut self, text: &str, voice: &str, rate: Option<f64>, pitch: Option<f64>) -> Result<Audio, String>;
}
