//! The command line of graphlink-voice. Every number is the owner's: none has a default (docs/voice-peer.md).
use crate::segment::Params;
use crate::peer::Numbers;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    /// The peer's name in the seat's `peers` fact (the regions are `/gl-<name>-ctl`, `-sc`, `-pc`).
    pub peer: String,
    pub numbers: Numbers,
    /// the file holding the token the seat made for this peer
    pub token_file: Option<String>,
    /// the four numbers of protocol v2 (docs/events-v2.md), all or none
    pub v2: Option<graphlink_shm::v2::V2Params>,
    pub ns: String,
    pub device: String,
    pub feed: Option<String>,
    pub vad_model: String,
    pub stt_model: String,
    pub stt_threads: i32,
    /// the speaker model (an ONNX file), and the speech length in milliseconds below which an utterance has no fingerprint
    pub spk_model: Option<String>,
    pub spk_min_ms: u64,
    pub params: Params,
    pub keep: usize,
    pub nap_ms: u64,
    pub die_with_parent: bool,
}

const VALUED: &[&str] = &["--peer", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes", "--token-file", "--ns", "--device", "--feed", "--vad-model", "--stt-model", "--stt-threads", "--vad-threshold",
    "--pre-roll-ms", "--hangover-ms", "--min-speech-ms", "--max-utterance-ms", "--keep", "--nap-ms", "--spk-model", "--spk-min-ms"];

pub fn parse(args: &[String]) -> Result<Serve, String> {
    let mut got: HashMap<&str, &str> = HashMap::new();
    let mut die_with_parent = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--die-with-parent" { die_with_parent = true; i += 1; continue; }
        let Some(opt) = VALUED.iter().find(|o| **o == a) else { return Err(format!("unknown option {a}")) };
        let Some(v) = args.get(i + 1) else { return Err(format!("{opt} needs a value")) };
        got.insert(opt, v);
        i += 2;
    }
    let text_or = |o: &str, d: String| -> Result<String, String> { match got.get(o) { Some(v) if !v.is_empty() => Ok(v.to_string()), Some(_) => Err(format!("{o} is empty")), None => Ok(d) } };
    fn num_or<T: std::str::FromStr>(got: &HashMap<&str, &str>, o: &str, d: T) -> Result<T, String> {
        match got.get(o) { None => Ok(d), Some(v) => v.parse::<T>().map_err(|_| format!("{o}: {v:?} is not a number")) }
    }
    let spk_model = got.get("--spk-model").filter(|v| !v.is_empty()).map(|v| v.to_string());
    let spk_min_ms = if spk_model.is_some() { num_or(&got, "--spk-min-ms", 500)? } else { 0 };
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    let numbers = Numbers { slots: num_or(&got, "--slots", 512)?, key_cap: num_or(&got, "--key-cap", 128)?, val_cap: num_or(&got, "--val-cap", 65536)?, epoch: num_or(&got, "--epoch", 1)?, spins: num_or(&got, "--spins", 1_000_000)?, depth: num_or(&got, "--depth", 32)? };
    let params = Params {
        threshold: num_or(&got, "--vad-threshold", 0.5)?, pre_roll_ms: num_or(&got, "--pre-roll-ms", 300)?, hangover_ms: num_or(&got, "--hangover-ms", 600)?,
        min_speech_ms: num_or(&got, "--min-speech-ms", 250)?, max_utterance_ms: num_or(&got, "--max-utterance-ms", 20000)?,
    };
    if !(0.0..=1.0).contains(&params.threshold) { return Err("--vad-threshold is a probability, 0 to 1".into()); }
    let peer = got.get("--peer").filter(|v| !v.is_empty()).map(|v| v.to_string()).ok_or("missing --peer (the peer's name: the one name that has no default)")?;
    Ok(Serve {
        peer, numbers, token_file: got.get("--token-file").map(|v| v.to_string()), v2, ns: got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(|| "voice".into()), device: text_or("--device", "default".into())?, feed: got.get("--feed").map(|v| v.to_string()),
        vad_model: text_or("--vad-model", format!("{}/silero_vad.onnx", models_dir()))?, stt_model: text_or("--stt-model", format!("{}/ggml-base-q5_1.bin", models_dir()))?, stt_threads: num_or(&got, "--stt-threads", 2)?, spk_model, spk_min_ms, params,
        keep: num_or(&got, "--keep", 20)?, nap_ms: num_or(&got, "--nap-ms", 20)?, die_with_parent,
    })
}

/// The folder the models are looked for in when a flag does not name them: `$HOME/.local/share/graphlink/models` (docs/voice-peer.md).
pub fn models_dir() -> String { format!("{}/.local/share/graphlink/models", std::env::var("HOME").unwrap_or_else(|_| ".".into())) }

/// The model files exist, or the answer names the file that is missing and what it is for. The peer downloads nothing.
pub fn check_models(vad: &str, stt: &str, spk: Option<&str>) -> Result<(), String> {
    for (what, path, file) in [("the voice activity model", Some(vad), "silero_vad.onnx"), ("the speech to text model", Some(stt), "ggml-base-q5_1.bin"), ("the speaker model", spk, "voxceleb_resnet34_LM.onnx")] {
        let Some(path) = path else { continue };
        if !std::path::Path::new(path).is_file() {
            return Err(format!("{what} is missing: {path}. Put the file there (the peer downloads nothing; the default is {file} in {}) or name another with its flag; docs/voice-peer.md says where to get it", models_dir()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
    const ALL: &[&str] = &["--peer", "voice", "--slots", "512", "--key-cap", "128", "--val-cap", "65536", "--epoch", "1", "--spins", "1000000", "--depth", "32", "--device", "plughw:1,0", "--vad-model", "v.onnx", "--stt-model", "s.bin",
        "--vad-threshold", "0.5", "--pre-roll-ms", "300", "--hangover-ms", "600", "--min-speech-ms", "250", "--max-utterance-ms", "20000", "--stt-threads", "2", "--nap-ms", "20", "--keep", "20", "--ns", "voice", "--token-file", "t"];
    #[test]
    fn the_peer_name_is_required_and_a_number_given_is_checked() {
        assert!(parse(&args(&ALL)).is_ok());
        for o in ["--slots", "--vad-threshold", "--stt-threads", "--nap-ms", "--hangover-ms"] {
            let at = ALL.iter().position(|a| *a == o).unwrap();
            let mut a: Vec<&str> = ALL.to_vec(); a[at + 1] = "soon";
            assert!(parse(&args(&a)).is_err(), "{o} is checked");
        }
        let mut a: Vec<&str> = ALL.to_vec(); a[at_of("--vad-threshold") + 1] = "1.5";
        assert!(parse(&args(&a)).is_err(), "a threshold is a probability");
        assert!(parse(&args(&[&ALL[..], &["--listen", "127.0.0.1:0"]].concat())).is_err(), "an unknown option is refused: the peer is reached through a bridge");
    }
    fn at_of(o: &str) -> usize { ALL.iter().position(|a| *a == o).unwrap() }

    #[test]
    fn only_the_peer_name_is_needed_every_other_flag_has_a_default() {
        let d = parse(&args(&["--peer", "voice"])).unwrap();
        assert_eq!((d.numbers.slots, d.numbers.key_cap, d.numbers.val_cap, d.numbers.epoch, d.numbers.spins, d.numbers.depth), (512, 128, 65536, 1, 1_000_000, 32));
        assert_eq!((d.device.as_str(), d.stt_threads, d.nap_ms, d.keep, d.ns.as_str()), ("default", 2, 20, 20, "voice"));
        assert_eq!((d.params.threshold, d.params.pre_roll_ms, d.params.hangover_ms, d.params.min_speech_ms, d.params.max_utterance_ms), (0.5, 300, 600, 250, 20000));
        assert!(d.vad_model.ends_with("/graphlink/models/silero_vad.onnx") && d.stt_model.ends_with("/graphlink/models/ggml-base-q5_1.bin"), "{} {}", d.vad_model, d.stt_model);
        assert_eq!(d.v2, None, "the limits of the link stay the owner's: no default");
        assert_eq!(parse(&args(&["--peer", "voice", "--device", "plughw:1,0"])).unwrap().device, "plughw:1,0", "a flag given beats the default");
        assert!(parse(&args(&[])).is_err(), "the peer name has no default");
    }

    #[test]
    fn a_missing_model_is_named_with_the_folder_it_belongs_in_and_nothing_is_downloaded() {
        let e = check_models("/nowhere/silero_vad.onnx", "/nowhere/ggml-base-q5_1.bin", None).unwrap_err();
        assert!(e.contains("/nowhere/silero_vad.onnx") && e.contains("voice activity") && e.contains("docs/voice-peer.md"), "{e}");
        let d = std::env::temp_dir().join(format!("gl-voice-models-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let v = d.join("v.onnx"); std::fs::write(&v, "x").unwrap();
        let e = check_models(v.to_str().unwrap(), "/nowhere/ggml-base-q5_1.bin", Some("/nowhere/spk.onnx")).unwrap_err();
        assert!(e.contains("speech to text") && e.contains("/nowhere/ggml-base-q5_1.bin"), "{e}");
        let s = d.join("s.bin"); std::fs::write(&s, "x").unwrap();
        assert!(check_models(v.to_str().unwrap(), s.to_str().unwrap(), None).is_ok());
        assert!(check_models(v.to_str().unwrap(), s.to_str().unwrap(), Some("/nowhere/spk.onnx")).unwrap_err().contains("speaker"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_four_numbers_of_version_2_come_all_or_none() {
        assert_eq!(parse(&args(&ALL)).unwrap().v2, None);
        let ok = parse(&args(&[&ALL[..], &["--queue-bytes", "1048576", "--window", "64", "--stall-s", "600", "--reassembly-bytes", "1099511627776"]].concat())).unwrap();
        assert!(ok.v2.is_some());
        assert!(parse(&args(&[&ALL[..], &["--window", "64"]].concat())).is_err(), "some of the four is refused");
    }

    #[test]
    fn the_speaker_model_and_its_minimum_go_together() {
        let with = |extra: &[&str]| parse(&args(&[&ALL[..], extra].concat()));
        assert_eq!(with(&[]).unwrap().spk_model, None, "without the model there is no fingerprint");
        let ok = with(&["--spk-model", "w.onnx", "--spk-min-ms", "500"]).unwrap();
        assert_eq!((ok.spk_model.as_deref(), ok.spk_min_ms), (Some("w.onnx"), 500));
        assert_eq!(with(&["--spk-model", "w.onnx"]).unwrap().spk_min_ms, 500, "the minimum has a default of 500 ms (docs/voice-peer.md)");
        assert!(with(&["--spk-model", "w.onnx", "--spk-min-ms", "soon"]).is_err());
    }
}
