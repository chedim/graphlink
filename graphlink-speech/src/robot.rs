//! The robot voice `bit` (docs/speech-peer.md, "The engines"): `espeak-ng` as a separate process (it is GPL: it is never linked) makes the speech itself and writes a wav on its stdout.
use crate::synth::{Audio, Synth};
use std::process::{Command, Stdio};

/// The voice's name, and what it is made of: an English voice with the installed variant of the flattest pitch, at a speed and a pitch of its own (a proposal, not approved).
const VOICE: &str = "bit";
const VARIANT: &str = "en-us+robosoft5";
const SPEED: f64 = 160.0;
const PITCH: f64 = 50.0;

pub struct Robot { program: String }

impl Robot { pub fn new(program: &str) -> Robot { Robot { program: program.to_string() } } }

/// The samples and the rate of the wav `espeak-ng` writes to a pipe: its data chunk's length is a placeholder, so the data is what follows the header.
fn samples_of(wav: &[u8]) -> Result<Audio, String> {
    if wav.len() < 12 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" { return Err("its output is not a wav".into()); }
    let (mut at, mut rate) = (12, 0u32);
    while at + 8 <= wav.len() {
        let (id, len) = (&wav[at..at + 4], u32::from_le_bytes([wav[at + 4], wav[at + 5], wav[at + 6], wav[at + 7]]) as usize);
        let body = at + 8;
        if id == b"fmt " && body + 16 <= wav.len() {
            let (format, channels, bits) = (u16::from_le_bytes([wav[body], wav[body + 1]]), u16::from_le_bytes([wav[body + 2], wav[body + 3]]), u16::from_le_bytes([wav[body + 14], wav[body + 15]]));
            if (format, channels, bits) != (1, 1, 16) { return Err(format!("its wav is not mono 16 bit (format {format}, {channels} channels, {bits} bits)")); }
            rate = u32::from_le_bytes([wav[body + 4], wav[body + 5], wav[body + 6], wav[body + 7]]);
        } else if id == b"data" {
            let end = if len == 0 || body + len > wav.len() { wav.len() } else { body + len };
            let samples: Vec<f32> = wav[body..end].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
            return Ok(Audio { samples, rate });
        }
        at = body + len;
    }
    Err("its wav has no data".into())
}

impl Synth for Robot {
    fn voices(&self) -> Vec<String> { vec![VOICE.to_string()] }

    fn synth(&mut self, text: &str, voice: &str, rate: Option<f64>, pitch: Option<f64>) -> Result<Audio, String> {
        if voice != VOICE { return Err(format!("no voice {voice}")); }
        let speed = (SPEED * rate.unwrap_or(1.0)).round().clamp(80.0, 450.0);
        let pitch = (PITCH * pitch.unwrap_or(1.0)).round().clamp(0.0, 99.0);
        let p = &self.program;
        let out = Command::new(p).args(["--stdout", "-v", VARIANT, "-s", &speed.to_string(), "-p", &pitch.to_string(), "--", text]).stdin(Stdio::null()).output().map_err(|e| format!("cannot run {p}: {e}"))?;
        if !out.status.success() { return Err(format!("{p} failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim())); }
        let audio = samples_of(&out.stdout).map_err(|e| format!("{p}: {e}"))?;
        if audio.samples.is_empty() || audio.rate == 0 { return Err(format!("{p}: nothing to say in {text:?}")); }
        Ok(audio)
    }
}
