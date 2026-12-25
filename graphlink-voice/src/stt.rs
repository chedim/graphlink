//! Speech to text: whisper.cpp on the CPU, in a thread of its own, so that the link (and the mute) is served while an utterance is being read.
use std::sync::mpsc::{channel, Receiver, Sender};
use crate::speaker::{self, Embedder};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub struct Job { pub samples: Vec<f32>, pub duration_ms: u64, pub at: f64, pub epoch: u64 }
pub struct Done { pub text: String, pub confidence: f64, pub duration_ms: u64, pub at: f64, pub epoch: u64, pub level: f64, pub lang: String, pub vec: Vec<f32> }
pub struct Worker { pub tx: Sender<Job>, pub rx: Receiver<Done> }

/// Loads the model (an error here is the start's error) and starts the thread. `spk` is the speaker model and the speech length (milliseconds) below which an utterance has no fingerprint.
pub fn spawn(model: &str, threads: i32, spk: Option<(String, u64)>) -> Result<Worker, String> {
    let (tx, jobs) = channel::<Job>();
    let (done, rx) = channel::<Done>();
    let (ready_tx, ready) = channel::<Result<(), String>>();
    let model = model.to_string();
    std::thread::spawn(move || {
        let ctx = match WhisperContext::new_with_params(&model, WhisperContextParameters::default()) {
            Ok(c) => c, Err(e) => { let _ = ready_tx.send(Err(format!("cannot load {model}: {e}"))); return; }
        };
        let mut state = match ctx.create_state() { Ok(s) => s, Err(e) => { let _ = ready_tx.send(Err(format!("whisper: {e}"))); return; } };
        let mut spk = match spk.map(|(path, min_ms)| Embedder::load(&path).map(|e| (e, min_ms))).transpose() {
            Ok(s) => s, Err(e) => { let _ = ready_tx.send(Err(e)); return; }
        };
        let _ = ready_tx.send(Ok(()));
        for job in jobs {
            let level = speaker::level(&job.samples);
            // the fingerprint: of the utterance as it was cut (the speech with its pre-roll and hangover), only when the speech is long enough
            let t_spk = std::time::Instant::now();
            let vec = match spk.as_mut() {
                Some((e, min_ms)) if job.duration_ms >= *min_ms => e.embed(&job.samples).unwrap_or_else(|e| { eprintln!("graphlink-voice: fingerprint: {e}"); vec![] }),
                _ => vec![],
            };
            if !vec.is_empty() { eprintln!("graphlink-voice: fingerprint of {} ms of audio in {} ms", job.samples.len() / 16, t_spk.elapsed().as_millis()); }
            let mut samples = job.samples;
            if samples.len() < 16000 { samples.resize(16000, 0.0); }   // whisper reads at least a second
            let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            p.set_n_threads(threads);
            p.set_language(Some("auto"));
            p.set_translate(false);
            p.set_no_context(true);
            p.set_print_special(false); p.set_print_progress(false); p.set_print_realtime(false); p.set_print_timestamps(false);
            let t0 = std::time::Instant::now();
            if let Err(e) = state.full(p, &samples) { eprintln!("graphlink-voice: whisper: {e}"); continue; }
            eprintln!("graphlink-voice: read {} ms of audio in {} ms", samples.len() / 16, t0.elapsed().as_millis());
            let (mut text, mut sum, mut n) = (String::new(), 0.0f64, 0u32);
            for seg in state.as_iter() {
                if let Ok(t) = seg.to_str_lossy() { text.push_str(&t); }
                for i in 0..seg.n_tokens() {
                    let Some(tok) = seg.get_token(i) else { continue };
                    if tok.to_str_lossy().map(|t| t.starts_with('[') || t.starts_with('<')).unwrap_or(true) { continue; }   // the marks of the model, not words
                    sum += tok.token_probability() as f64; n += 1;
                }
            }
            let lang = whisper_rs::get_lang_str(state.full_lang_id_from_state()).unwrap_or("").to_string();
            let _ = done.send(Done { text: text.trim().to_string(), confidence: if n == 0 { 0.0 } else { sum / n as f64 }, duration_ms: job.duration_ms, at: job.at, epoch: job.epoch, level, lang, vec });
        }
    });
    ready.recv().map_err(|_| "the speech to text thread ended".to_string())??;
    Ok(Worker { tx, rx })
}

/// Whether a transcript is a sound mark of the model and not words: empty, or wholly in brackets (`[BLANK_AUDIO]`, `(music)`).
pub fn is_mark(text: &str) -> bool {
    let t = text.trim();
    t.is_empty() || ((t.starts_with('[') && t.ends_with(']')) || (t.starts_with('(') && t.ends_with(')')) || (t.starts_with('*') && t.ends_with('*')))
}

#[cfg(test)]
mod tests {
    use super::is_mark;
    #[test]
    fn sound_marks_are_not_words() {
        for m in ["", "  ", "[BLANK_AUDIO]", "(music)", "*sigh*", " [ Silence ] "] { assert!(is_mark(m), "{m:?}"); }
        for w in ["hello", "(maybe) yes", "yes [sic]"] { assert!(!is_mark(w), "{w:?}"); }
    }
}
