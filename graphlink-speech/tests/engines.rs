//! The real engines on their models (docs/speech-peer.md, "Tests"): run where the models are, `GRAPHLINK_SPEECH_MODELS=<dir>` (the folder with `piper/` and `kokoro/`). Without it the tests do nothing.
#![cfg(feature = "engines")]
use graphlink_speech::kokoro::Kokoro;
use graphlink_speech::piper::Piper;
use graphlink_speech::robot::Robot;
use graphlink_speech::synth::{Audio, Synth};

fn models() -> Option<String> { std::env::var("GRAPHLINK_SPEECH_MODELS").ok().filter(|d| !d.is_empty()) }
const ESPEAK: &str = "espeak-ng";

fn piper(dir: &str) -> Piper { Piper::new(&[("ljspeech".to_string(), format!("{dir}/piper/en_US-ljspeech-medium.onnx"))], ESPEAK) }
fn kokoro(dir: &str) -> Kokoro { Kokoro::new(&format!("{dir}/kokoro/model_q8f16.onnx"), &format!("{dir}/kokoro/tokenizer.json"), &[("heart".to_string(), format!("{dir}/kokoro/voices/af_heart.bin"))], ESPEAK) }

/// the speech is audio: not empty, no NaN, not clipped, of the engine's rate, and its length is sane for the sentence (0.05 to 0.15 seconds a character: a proposal, not approved)
fn sane(a: &Audio, rate: u32, text: &str) {
    assert_eq!(a.rate, rate);
    assert!(!a.samples.is_empty());
    assert!(a.samples.iter().all(|x| x.is_finite()), "no NaN");
    let peak = a.samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak > 0.05 && peak <= 1.0, "peak {peak}");
    let (secs, chars) = (a.samples.len() as f64 / a.rate as f64, text.chars().count() as f64);
    assert!(secs >= chars * 0.05 && secs <= chars * 0.15, "{secs} s for {chars} characters");
}

fn two_texts_differ(s: &mut dyn Synth, voice: &str) {
    let a = s.synth("Hello, I am Memo.", voice, None, None).unwrap();
    let b = s.synth("Beep boop, boot ok.", voice, None, None).unwrap();
    assert_ne!(a.samples, b.samples, "two texts give two speeches");
}

#[test]
fn piper_says_a_sentence() {
    let Some(d) = models() else { return };
    let mut p = piper(&d);
    let text = "Hello, I am Memo.";
    sane(&p.synth(text, "ljspeech", None, None).unwrap(), 22050, text);
    two_texts_differ(&mut p, "ljspeech");
    let fast = p.synth(text, "ljspeech", Some(2.0), None).unwrap();
    let slow = p.synth(text, "ljspeech", None, None).unwrap();
    assert!(fast.samples.len() < slow.samples.len() * 3 / 4, "rate 2 is shorter: {} against {}", fast.samples.len(), slow.samples.len());
    assert!(p.synth("Hi", "nobody", None, None).unwrap_err().contains("nobody"));
}

#[test]
fn kokoro_says_a_sentence() {
    let Some(d) = models() else { return };
    let mut k = kokoro(&d);
    let text = "Hello, I am Memo.";
    sane(&k.synth(text, "heart", None, None).unwrap(), 24000, text);
    two_texts_differ(&mut k, "heart");
}

#[test]
fn a_missing_model_is_a_reason_naming_the_file() {
    let Some(_) = models() else { return };
    let mut p = Piper::new(&[("gone".to_string(), "/no/such/voice.onnx".to_string())], ESPEAK);
    assert!(p.synth("Hi", "gone", None, None).unwrap_err().contains("/no/such/voice.onnx"));
    let mut k = Kokoro::new("/no/such/k.onnx", "/no/such/t.json", &[("v".to_string(), "/no/such/v.bin".to_string())], ESPEAK);
    assert!(k.synth("Hi", "v", None, None).unwrap_err().contains("/no/such/t.json"));
}

#[test]
fn bit_says_a_sentence_with_the_real_espeak() {
    let Some(_) = models() else { return };
    let mut b = Robot::new(ESPEAK);
    let a = b.synth("boot ok.", "bit", None, None).unwrap();
    assert!(a.rate >= 8000 && a.samples.len() as u32 > a.rate / 4, "rate {} and {} samples", a.rate, a.samples.len());
    assert!(a.samples.iter().all(|x| x.is_finite()), "no NaN");
    let peak = a.samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak > 0.05 && peak < 1.0, "peak {peak}: not silent, not clipped");
    let other = b.synth("err. 0.", "bit", None, None).unwrap();
    assert_ne!(a.samples, other.samples, "two texts give two speeches");
    let fast = b.synth("boot ok.", "bit", Some(2.0), None).unwrap();
    assert!(fast.samples.len() < a.samples.len() * 3 / 4, "rate 2 is shorter: {} against {}", fast.samples.len(), a.samples.len());
}
