//! The speaker fingerprint against the real model (docs/voice-peer.md, "The speaker fingerprint"). Needs `GRAPHLINK_VOICE_MODELS=<dir with wespeaker-resnet34-lm/>` and `espeak-ng`
//! for its voices; without them the tests say so and pass, like the other model-backed tests of this crate. The `espeak-ng` voices are a weak stand-in for different people:
//! these tests show that the vector repeats and separates, not that it identifies a real voice.
use graphlink_voice::speaker::{cosine, level, Embedder};
use std::path::PathBuf;
use std::process::Command;

fn model() -> Option<String> {
    let p = PathBuf::from(std::env::var("GRAPHLINK_VOICE_MODELS").ok()?).join("wespeaker-resnet34-lm/voxceleb_resnet34_LM.onnx");
    p.exists().then(|| p.to_string_lossy().into_owned())
}

/// speech of an `espeak-ng` voice, resampled to 16 kHz
fn speech(voice: &str, text: &str) -> Option<Vec<f32>> {
    let raw = std::env::temp_dir().join(format!("gl-spk-{}-{}.wav", std::process::id(), voice.replace('+', "_")));
    let ok = Command::new("espeak-ng").args(["-v", voice, "-s", "140", "-w"]).arg(&raw).arg(text).status().ok()?.success();
    if !ok { return None; }
    let mut r = hound::WavReader::open(&raw).ok()?;
    let rate = r.spec().sample_rate as f64;
    let xs: Vec<f32> = r.samples::<i16>().map(|s| s.unwrap() as f32 / 32768.0).collect();
    let _ = std::fs::remove_file(&raw);
    let n = (xs.len() as f64 * 16000.0 / rate) as usize;
    Some((0..n).map(|i| { let p = i as f64 * rate / 16000.0; let (a, f) = (p as usize, p.fract() as f32); let b = xs.get(a + 1).copied().unwrap_or(xs[a]); xs[a] * (1.0 - f) + b * f }).collect())
}

const A: &str = "the quick brown fox jumps over the lazy dog";
const B: &str = "she sells sea shells by the sea shore every single morning";

#[test]
fn the_fingerprint_has_256_numbers_of_length_one_and_is_the_same_twice() {
    let Some(path) = model() else { eprintln!("skipped: no speaker model in GRAPHLINK_VOICE_MODELS"); return };
    let Some(xs) = speech("en-us+m3", A) else { eprintln!("skipped: no espeak-ng"); return };
    let mut e = Embedder::load(&path).unwrap();
    let v = e.embed(&xs).unwrap();
    assert_eq!(v.len(), 256);
    let len: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((len - 1.0).abs() < 1.0e-4, "length {len}");
    assert!(v.iter().all(|x| x.is_finite()));
    let again = e.embed(&xs).unwrap();
    assert!(cosine(&v, &again) > 0.9999, "the same samples give the same vector: {}", cosine(&v, &again));
}

#[test]
fn the_same_speech_in_two_different_rooms_of_hiss_gives_the_same_vector() {
    let Some(path) = model() else { eprintln!("skipped: no speaker model in GRAPHLINK_VOICE_MODELS"); return };
    let Some(xs) = speech("en-us+m3", A) else { eprintln!("skipped: no espeak-ng"); return };
    let mut e = Embedder::load(&path).unwrap();
    let clean = e.embed(&xs).unwrap();
    // hiss of a fixed seed, in 16-bit units; the synthetic speech has digital silence between its words, which no room has: the clean copy is only for the record
    let with_hiss = |seed: u32, amp: f32| -> Vec<f32> {
        let mut x: u32 = seed;
        xs.iter().map(|s| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); s + (((x >> 16) as f32 / 65535.0) * 2.0 - 1.0) * amp / 32768.0 }).collect()
    };
    let (a, b) = (e.embed(&with_hiss(99, 30.0)).unwrap(), e.embed(&with_hiss(7, 30.0)).unwrap());
    let (c_ab, c_clean) = (cosine(&a, &b), cosine(&clean, &a));
    eprintln!("the same speech with two different hisses of 30 units (about -60 dB): cosine {c_ab:.3}; against the clean synthetic copy (digital silence between words): {c_clean:.3}; the speech's own level {:.3}", level(&xs));
    assert!(c_ab > 0.95, "two hisses of the same room give the cosine {c_ab}");
}

#[test]
fn another_voice_is_further_away_than_the_same_voice_saying_something_else() {
    let Some(path) = model() else { eprintln!("skipped: no speaker model in GRAPHLINK_VOICE_MODELS"); return };
    let (Some(m_a), Some(m_b), Some(f_a), Some(f_b)) = (speech("en-us+m3", A), speech("en-us+m3", B), speech("en-us+f2", A), speech("en-us+f2", B)) else { eprintln!("skipped: no espeak-ng"); return };
    let mut e = Embedder::load(&path).unwrap();
    let (vm_a, vm_b, vf_a, vf_b) = (e.embed(&m_a).unwrap(), e.embed(&m_b).unwrap(), e.embed(&f_a).unwrap(), e.embed(&f_b).unwrap());
    let (same_m, same_f) = (cosine(&vm_a, &vm_b), cosine(&vf_a, &vf_b));
    let (diff_a, diff_b) = (cosine(&vm_a, &vf_a), cosine(&vm_b, &vf_b));
    eprintln!("same voice, other phrase: m3 {same_m:.3}, f2 {same_f:.3}; other voice, same phrase: {diff_a:.3} and {diff_b:.3}");
    assert!(same_m > diff_a.max(diff_b) && same_f > diff_a.max(diff_b), "the same voice is closer than another voice");
}
