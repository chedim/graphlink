//! The cutting of utterances out of a stream of windows and the probability of speech of each (docs/voice-peer.md). Pure: no model, no clock, no device.

/// The samples of one window: 32 ms at 16 kHz, what the voice activity model takes.
pub const WINDOW: usize = 512;
/// The length of a window in milliseconds.
pub const WINDOW_MS: u64 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params { pub threshold: f32, pub pre_roll_ms: u64, pub hangover_ms: u64, pub min_speech_ms: u64, pub max_utterance_ms: u64 }

/// What was heard: the samples (the pre-roll, the speech and the hangover; mono 16 kHz) and the length of the speech itself.
#[derive(Debug, PartialEq)]
pub struct Utterance { pub samples: Vec<f32>, pub duration_ms: u64 }

pub struct Segmenter {
    p: Params,
    /// the last windows before the speech, kept for its pre-roll
    ring: std::collections::VecDeque<Vec<f32>>,
    cur: Option<Cur>,
}

struct Cur { samples: Vec<f32>, speech_windows: u64, quiet_windows: u64 }

fn windows(ms: u64) -> u64 { ms.div_ceil(WINDOW_MS) }

impl Segmenter {
    pub fn new(p: Params) -> Segmenter { Segmenter { p, ring: Default::default(), cur: None } }

    /// Forgets what is being heard (the microphone was muted).
    pub fn reset(&mut self) { self.ring.clear(); self.cur = None; }

    /// One window and its probability of speech; the utterance it ends, if it ends one.
    pub fn push(&mut self, window: &[f32], prob: f32) -> Option<Utterance> {
        let speech = prob >= self.p.threshold;
        let Some(cur) = self.cur.as_mut() else {
            if speech {
                let mut samples: Vec<f32> = self.ring.drain(..).flatten().collect();
                samples.extend_from_slice(window);
                self.cur = Some(Cur { samples, speech_windows: 1, quiet_windows: 0 });
            } else {
                self.ring.push_back(window.to_vec());
                while self.ring.len() as u64 > windows(self.p.pre_roll_ms) { self.ring.pop_front(); }
            }
            return None;
        };
        cur.samples.extend_from_slice(window);
        if speech { cur.speech_windows += 1; cur.quiet_windows = 0; } else { cur.quiet_windows += 1; }
        let ended = cur.quiet_windows >= windows(self.p.hangover_ms) || cur.speech_windows * WINDOW_MS >= self.p.max_utterance_ms;
        if !ended { return None; }
        let done = self.cur.take()?;
        self.ring.clear();
        (done.speech_windows * WINDOW_MS >= self.p.min_speech_ms).then(|| Utterance { duration_ms: done.speech_windows * WINDOW_MS, samples: done.samples })
    }
}
