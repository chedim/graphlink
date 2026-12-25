//! Piper voices on ONNX Runtime (docs/speech-peer.md, "The engines"): a voice's `.onnx` and the `.onnx.json` next to it; phonemes by `espeak-ng`; the voice is loaded when it is first used.
use crate::cli::Named;
use crate::espeak;
use crate::onnx::{env, err};
use crate::phon::{clauses, piper_ids};
use crate::synth::{Audio, Synth};
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;

struct Voice { model: String, session: Option<(Session, Meta)> }
struct Meta { map: HashMap<String, Vec<i64>>, rate: u32, espeak: String, noise: f32, length: f32, noise_w: f32 }

pub struct Piper { voices: Vec<(String, Voice)>, espeak: String }

impl Piper {
    pub fn new(voices: &[Named], espeak: &str) -> Piper { Piper { voices: voices.iter().map(|(n, m)| (n.clone(), Voice { model: m.clone(), session: None })).collect(), espeak: espeak.to_string() } }
}

fn load(model: &str) -> Result<(Session, Meta), String> {
    let json_path = format!("{model}.json");
    let text = std::fs::read_to_string(&json_path).map_err(|e| format!("cannot read {json_path}: {e}"))?;
    let j: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{json_path}: {e}"))?;
    let map: HashMap<String, Vec<i64>> = serde_json::from_value(j["phoneme_id_map"].clone()).map_err(|e| format!("{json_path}: phoneme_id_map: {e}"))?;
    let f = |v: &serde_json::Value, what: &str| v.as_f64().map(|x| x as f32).ok_or_else(|| format!("{json_path}: {what} is missing"));
    let meta = Meta {
        map, rate: j["audio"]["sample_rate"].as_u64().ok_or_else(|| format!("{json_path}: audio.sample_rate is missing"))? as u32, espeak: j["espeak"]["voice"].as_str().unwrap_or("en-us").to_string(),
        noise: f(&j["inference"]["noise_scale"], "inference.noise_scale")?, length: f(&j["inference"]["length_scale"], "inference.length_scale")?, noise_w: f(&j["inference"]["noise_w"], "inference.noise_w")?,
    };
    let session = Session::builder(&env()?).map_err(err("onnx runtime"))?.with_intra_threads(2).map_err(err("onnx runtime"))?.commit_from_file(model).map_err(err(&format!("cannot load {model}")))?;
    Ok((session, meta))
}

impl Synth for Piper {
    fn voices(&self) -> Vec<String> { self.voices.iter().map(|(n, _)| n.clone()).collect() }

    fn synth(&mut self, text: &str, voice: &str, rate: Option<f64>, pitch: Option<f64>) -> Result<Audio, String> {
        let espeak_program = self.espeak.clone();
        let v = self.voices.iter_mut().find(|(n, _)| n == voice).map(|(_, v)| v).ok_or_else(|| format!("no voice {voice}"))?;
        if v.session.is_none() { v.session = Some(load(&v.model)?); }
        let (session, meta) = v.session.as_mut().ok_or("the voice is not loaded")?;
        let mut phonemized = vec![];
        for (c, mark) in clauses(text) { phonemized.push((espeak::phonemes(&espeak_program, &meta.espeak, &c)?, mark)); }
        let ids = piper_ids(&meta.map, &phonemized);
        if ids.len() <= 2 { return Err(format!("{voice}: nothing to say in {text:?}")); }
        let (rate, pitch) = (rate.unwrap_or(1.0), pitch.unwrap_or(1.0));
        let length = meta.length * (pitch / rate) as f32;
        let n = ids.len() as i64;
        let out = session.run(ort::inputs![
            "input" => Tensor::from_array(([1i64, n], ids)).map_err(err("input"))?,
            "input_lengths" => Tensor::from_array(([1i64], vec![n])).map_err(err("input_lengths"))?,
            "scales" => Tensor::from_array(([3i64], vec![meta.noise, length, meta.noise_w])).map_err(err("scales"))?,
        ]).map_err(err(&format!("piper {voice}")))?;
        let (_, samples) = out["output"].try_extract_tensor::<f32>().map_err(err("output"))?;
        Ok(Audio { samples: samples.to_vec(), rate: (meta.rate as f64 * pitch).round() as u32 })
    }
}
