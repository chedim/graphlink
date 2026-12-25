//! The pure parts of the engines and the real speaker (docs/speech-peer.md, "Tests"): no ONNX Runtime, no model.
use graphlink_speech::aplay::Aplay;
use graphlink_speech::phon::{clauses, kokoro_tokens, piper_ids};
use graphlink_speech::play::Player;
use graphlink_speech::synth::Audio;
use graphlink_speech::wav;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[test]
fn the_text_is_cut_into_clauses_at_its_marks_and_a_mark_is_kept_with_its_clause() {
    let c = clauses("Hello, I am Memo. Ready?");
    assert_eq!(c, vec![("Hello".to_string(), Some(',')), ("I am Memo".to_string(), Some('.')), ("Ready".to_string(), Some('?'))]);
    assert_eq!(clauses("Hi there"), vec![("Hi there".to_string(), None)], "no mark: one clause");
    assert_eq!(clauses("  ...Wait!  "), vec![("Wait".to_string(), Some('!'))], "empty clauses are dropped");
    assert!(clauses("   ").is_empty());
}

#[test]
fn piper_ids_are_the_begin_the_pad_after_each_phoneme_and_the_end() {
    let map: HashMap<String, Vec<i64>> = [("_", 0), ("^", 1), ("$", 2), ("a", 10), ("b", 11), (".", 3), (" ", 4)].iter().map(|(k, v)| (k.to_string(), vec![*v])).collect();
    assert_eq!(piper_ids(&map, &[("ab".to_string(), Some('.'))]), vec![1, 10, 0, 11, 0, 3, 0, 2], "the mark is a phoneme too");
    assert_eq!(piper_ids(&map, &[("a b".to_string(), None)]), vec![1, 10, 0, 4, 0, 11, 0, 2]);
    assert_eq!(piper_ids(&map, &[("aXb".to_string(), None)]), vec![1, 10, 0, 11, 0, 2], "a phoneme the voice has no id for is dropped");
}

#[test]
fn kokoro_tokens_map_the_diphthongs_to_the_models_symbols_and_wrap_with_zero() {
    let vocab: HashMap<char, i64> = [('A', 1), ('h', 2), (' ', 3), ('ʤ', 4), ('I', 5)].into_iter().collect();
    assert_eq!(kokoro_tokens(&vocab, "heɪ dʒ"), vec![0, 2, 1, 3, 4, 0], "eɪ is A and dʒ is ʤ");
    assert_eq!(kokoro_tokens(&vocab, "haɪ?"), vec![0, 2, 5, 0], "a symbol with no id (the ?) is dropped");
}

#[test]
fn a_wav_is_a_mono_sixteen_bit_file_and_a_sample_beyond_one_is_clipped() {
    let w = wav::encode(&[0.0, 0.5, -1.0, 2.0], 22050);
    assert_eq!(&w[0..4], b"RIFF");
    assert_eq!(&w[8..12], b"WAVE");
    assert_eq!(u16::from_le_bytes([w[22], w[23]]), 1, "mono");
    assert_eq!(u32::from_le_bytes([w[24], w[25], w[26], w[27]]), 22050, "the rate");
    assert_eq!(u16::from_le_bytes([w[34], w[35]]), 16, "bits");
    assert_eq!(w.len(), 44 + 8);
    let s = |i: usize| i16::from_le_bytes([w[44 + 2 * i], w[45 + 2 * i]]);
    assert_eq!((s(0), s(1), s(2), s(3)), (0, 16384, -32767, 32767));
}

/// One program-running test at a time: a script written in one test thread and run in another can meet a fork of a third that still holds the file open for writing, and the exec then fails with "Text file busy" on Linux.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn script(dir: &std::path::Path, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("fake-aplay");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().into_owned()
}
fn scratch(name: &str) -> std::path::PathBuf { let d = std::env::temp_dir().join(format!("graphlink-speech-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }

#[test]
fn the_real_player_runs_aplay_on_a_wav_ends_when_it_ends_and_stop_kills_only_its_child() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = scratch("player");
    let log = d.join("args");
    let quick = script(&d, &format!("echo \"$@\" > {}", log.display()));
    let audio = Audio { samples: vec![0.1; 100], rate: 8000 };
    let mut p = Aplay::new(&quick, "plughw:1,0", d.join("tmp")).unwrap();
    p.play(&audio, 0.0).unwrap();
    let end = Instant::now() + Duration::from_secs(2);
    while !p.finished(0.0) && Instant::now() < end { std::thread::sleep(Duration::from_millis(10)); }
    assert!(p.finished(0.0), "it ends when aplay ends");
    let args = std::fs::read_to_string(&log).unwrap();
    assert!(args.starts_with("-q -D plughw:1,0 ") && args.trim_end().ends_with(".wav"), "the device and a wav file: {args}");
    assert_eq!(std::fs::read_dir(d.join("tmp")).unwrap().count(), 0, "the wav is removed when it ends");
    let slow = script(&d, "sleep 30");
    let mut p = Aplay::new(&slow, "plughw:1,0", d.join("tmp")).unwrap();
    p.play(&audio, 0.0).unwrap();
    assert!(!p.finished(0.0), "still playing");
    let t = Instant::now();
    p.stop();
    assert!(p.finished(0.0) && t.elapsed() < Duration::from_secs(2), "stop ends it at once");
    assert_eq!(std::fs::read_dir(d.join("tmp")).unwrap().count(), 0, "and removes the wav");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_player_whose_aplay_fails_says_why_after_it_ends() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = scratch("fails");
    let busy = script(&d, "echo 'audio open error: Device or resource busy' >&2; exit 1");
    let mut p = Aplay::new(&busy, "plughw:1,0", d.join("tmp")).unwrap();
    p.play(&Audio { samples: vec![0.1; 100], rate: 8000 }, 0.0).unwrap();
    let end = Instant::now() + Duration::from_secs(2);
    while !p.finished(0.0) && Instant::now() < end { std::thread::sleep(Duration::from_millis(10)); }
    let why = p.failure().expect("a failed aplay is a failure, not a finished speech");
    assert!(why.contains("busy") && why.contains("plughw:1,0"), "{why}");
    assert_eq!(p.failure(), None, "said once");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_player_whose_program_is_missing_says_which() {
    let d = scratch("missing");
    let mut p = Aplay::new("/no/such/aplay", "plughw:1,0", d.join("tmp")).unwrap();
    let e = p.play(&Audio { samples: vec![0.0; 10], rate: 8000 }, 0.0).unwrap_err();
    assert!(e.contains("/no/such/aplay"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}
