//! The cutting of utterances (docs/voice-peer.md, "How an utterance is cut and read"), on probabilities made by the test: no model is needed.
use graphlink_voice::segment::{Params, Segmenter, Utterance, WINDOW};

// a window is 32 ms: pre-roll 320 ms = 10 windows, hangover 640 ms = 20 windows, at least 256 ms = 8 windows of speech, at most 1024 ms = 32 windows
fn params() -> Params { Params { threshold: 0.5, pre_roll_ms: 320, hangover_ms: 640, min_speech_ms: 256, max_utterance_ms: 1024 } }

/// feeds `plan` (true = a speech window) and returns the utterances; each window's samples are its own index, so the test can tell which windows an utterance holds
fn run(plan: &[bool]) -> Vec<Utterance> {
    let mut s = Segmenter::new(params());
    let mut out = vec![];
    for (i, speech) in plan.iter().enumerate() {
        let w = vec![i as f32; WINDOW];
        if let Some(u) = s.push(&w, if *speech { 0.9 } else { 0.1 }) { out.push(u); }
    }
    out
}
fn n(speech: bool, k: usize) -> Vec<bool> { vec![speech; k] }
fn cat(parts: &[Vec<bool>]) -> Vec<bool> { parts.concat() }

#[test]
fn silence_gives_no_utterance() { assert!(run(&n(false, 300)).is_empty()); }

#[test]
fn a_burst_is_one_utterance_after_the_hangover_with_its_pre_roll() {
    let got = run(&cat(&[n(false, 30), n(true, 12), n(false, 40)]));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].duration_ms, 12 * 32, "the duration is the speech, not the pre-roll or the hangover");
    assert_eq!(got[0].samples.len(), (10 + 12 + 20) * WINDOW, "10 windows before, the speech, 20 windows of hangover");
    assert_eq!(got[0].samples[0], 20.0, "the pre-roll starts 10 windows before the first speech window (index 30)");
}

#[test]
fn a_burst_that_is_too_short_is_a_noise() { assert!(run(&cat(&[n(false, 5), n(true, 7), n(false, 60)])).is_empty()); }

#[test]
fn a_pause_shorter_than_the_hangover_does_not_split() {
    assert_eq!(run(&cat(&[n(true, 10), n(false, 12), n(true, 10), n(false, 40)])).len(), 1);
}

#[test]
fn a_pause_longer_than_the_hangover_splits() {
    assert_eq!(run(&cat(&[n(true, 10), n(false, 25), n(true, 10), n(false, 40)])).len(), 2);
}

#[test]
fn a_long_run_is_cut_at_the_longest_utterance() {
    let got = run(&cat(&[n(true, 100), n(false, 40)]));
    assert!(got.len() >= 3, "{} utterances", got.len());
    assert!(got.iter().all(|u| u.duration_ms <= 1024), "no utterance is longer than --max-utterance-ms");
}

#[test]
fn reset_drops_the_utterance_being_heard() {
    let mut s = Segmenter::new(params());
    for _ in 0..12 { assert!(s.push(&vec![0.0; WINDOW], 0.9).is_none()); }
    s.reset();
    for _ in 0..40 { assert!(s.push(&vec![0.0; WINDOW], 0.1).is_none(), "what was heard before the reset is gone"); }
}

#[test]
fn the_oldest_utterances_are_retired_past_the_ones_kept() {
    let mut ids: std::collections::VecDeque<String> = (1..=5).map(|i| format!("u{i}")).collect();
    assert_eq!(graphlink_voice::bridge::to_retire(&mut ids, 3), vec!["u1", "u2"]);
    assert_eq!(ids, vec!["u3", "u4", "u5"]);
    assert!(graphlink_voice::bridge::to_retire(&mut ids, 3).is_empty());
}
