//! Kokoro-82M on ONNX Runtime (docs/speech-peer.md, "The engines"): the model, its tokenizer's vocabulary and a table of style vectors for each voice; loaded when first used.
use crate::cli::Named;
use crate::espeak;
use crate::onnx::{env, err};
use crate::phon::{clauses, kokoro_tokens};
use crate::synth::{Audio, Synth};
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;

/// The model's own limits: 510 tokens a run and 256 numbers in a style (its voice files have a style for each length up to 510).
const MAX_TOKENS: usize = 510;
const STYLE: usize = 256;
const RATE: u32 = 24000;
const ESPEAK_VOICE: &str = "en-us";

pub struct Kokoro { model: String, tokens: String, voices: Vec<Named>, espeak: String, loaded: Option<(Session, HashMap<char, i64>)> }

impl Kokoro {
    pub fn new(model: &str, tokens: &str, voices: &[Named], espeak: &str) -> Kokoro { Kokoro { model: model.into(), tokens: tokens.into(), voices: voices.to_vec(), espeak: espeak.into(), loaded: None } }
}

fn load(model: &str, tokens: &str) -> Result<(Session, HashMap<char, i64>), String> {
    let text = std::fs::read_to_string(tokens).map_err(|e| format!("cannot read {tokens}: {e}"))?;
    let j: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{tokens}: {e}"))?;
    let vocab: HashMap<char, i64> = j["model"]["vocab"].as_object().ok_or_else(|| format!("{tokens}: model.vocab is missing"))?.iter()
        .filter_map(|(k, v)| { let mut c = k.chars(); match (c.next(), c.next(), v.as_i64()) { (Some(c), None, Some(id)) => Some((c, id)), _ => None } }).collect();
    // the graph optimiser of the runtime crashes the process on this model's half-precision graph: it is run as it is
    let session = Session::builder(&env()?).map_err(err("onnx runtime"))?.with_intra_threads(2).map_err(err("onnx runtime"))?
        .with_optimization_level(GraphOptimizationLevel::Disable).map_err(err("onnx runtime"))?.commit_from_file(model).map_err(err(&format!("cannot load {model}")))?;
    for want in ["input_ids", "style", "speed"] { if !session.inputs().iter().any(|i| i.name() == want) { return Err(format!("{model}: no input {want} (it has {})", session.inputs().iter().map(|i| i.name()).collect::<Vec<_>>().join(", "))); } }
    Ok((session, vocab))
}

/// The style of a voice for a run of `n` tokens (without the two zeros): the row `n` of its table.
fn style(file: &str, n: usize) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("cannot read {file}: {e}"))?;
    let rows = bytes.len() / 4 / STYLE;
    if rows == 0 { return Err(format!("{file}: not a table of styles")); }
    let row = n.min(rows - 1);
    Ok(bytes[row * STYLE * 4..(row + 1) * STYLE * 4].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
}

impl Synth for Kokoro {
    fn voices(&self) -> Vec<String> { self.voices.iter().map(|(n, _)| n.clone()).collect() }

    fn synth(&mut self, text: &str, voice: &str, rate: Option<f64>, pitch: Option<f64>) -> Result<Audio, String> {
        let file = self.voices.iter().find(|(n, _)| n == voice).map(|(_, f)| f.clone()).ok_or_else(|| format!("no voice {voice}"))?;
        if self.loaded.is_none() { self.loaded = Some(load(&self.model, &self.tokens)?); }
        let (session, vocab) = self.loaded.as_mut().ok_or("the model is not loaded")?;
        let (rate, pitch) = (rate.unwrap_or(1.0), pitch.unwrap_or(1.0));
        // the clauses, packed into runs the model takes
        let mut runs: Vec<Vec<i64>> = vec![];
        let mut cur = String::new();
        for (c, mark) in clauses(text) {
            let mut ph = espeak::phonemes(&self.espeak, ESPEAK_VOICE, &c)?;
            if let Some(m) = mark { ph.push(m); }
            let joined = if cur.is_empty() { ph.clone() } else { format!("{cur} {ph}") };
            if kokoro_tokens(vocab, &joined).len() - 2 > MAX_TOKENS && !cur.is_empty() { runs.push(kokoro_tokens(vocab, &cur)); cur = ph; } else { cur = joined; }
        }
        if !cur.is_empty() { runs.push(kokoro_tokens(vocab, &cur)); }
        let mut samples = vec![];
        for ids in runs {
            let n = ids.len() - 2;
            if n == 0 { continue }
            if n > MAX_TOKENS { return Err(format!("{voice}: a clause of {n} tokens is longer than the model's {MAX_TOKENS}")); }
            let len = ids.len() as i64;
            let out = session.run(ort::inputs![
                "input_ids" => Tensor::from_array(([1i64, len], ids)).map_err(err("input_ids"))?,
                "style" => Tensor::from_array(([1i64, STYLE as i64], style(&file, n)?)).map_err(err("style"))?,
                "speed" => Tensor::from_array(([1i64], vec![(rate / pitch) as f32])).map_err(err("speed"))?,
            ]).map_err(err(&format!("kokoro {voice}")))?;
            let (_, wave) = out["waveform"].try_extract_tensor::<f32>().map_err(err("waveform"))?;
            samples.extend_from_slice(wave);
        }
        if samples.is_empty() { return Err(format!("{voice}: nothing to say in {text:?}")); }
        Ok(Audio { samples, rate: (RATE as f64 * pitch).round() as u32 })
    }
}
