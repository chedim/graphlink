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
    let text = |o: &str| got.get(o).filter(|v| !v.is_empty()).map(|v| v.to_string()).ok_or_else(|| format!("missing {o} (no default: it is the owner's choice)"));
    fn num<T: std::str::FromStr>(got: &HashMap<&str, &str>, o: &str) -> Result<T, String> {
        let v = got.get(o).ok_or_else(|| format!("missing {o} (no default: it is the owner's number)"))?;
        v.parse::<T>().map_err(|_| format!("{o}: {v:?} is not a number"))
    }
    let spk_model = got.get("--spk-model").filter(|v| !v.is_empty()).map(|v| v.to_string());
    let spk_min_ms = if spk_model.is_some() { num(&got, "--spk-min-ms")? } else { 0 };
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    let numbers = Numbers { slots: num(&got, "--slots")?, key_cap: num(&got, "--key-cap")?, val_cap: num(&got, "--val-cap")?, epoch: num(&got, "--epoch")?, spins: num(&got, "--spins")?, depth: num(&got, "--depth")? };
    let params = Params {
        threshold: num(&got, "--vad-threshold")?, pre_roll_ms: num(&got, "--pre-roll-ms")?, hangover_ms: num(&got, "--hangover-ms")?,
        min_speech_ms: num(&got, "--min-speech-ms")?, max_utterance_ms: num(&got, "--max-utterance-ms")?,
    };
    if !(0.0..=1.0).contains(&params.threshold) { return Err("--vad-threshold is a probability, 0 to 1".into()); }
    Ok(Serve {
        peer: text("--peer")?, numbers, token_file: got.get("--token-file").map(|v| v.to_string()), v2, ns: got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(|| "voice".into()), device: text("--device")?, feed: got.get("--feed").map(|v| v.to_string()),
        vad_model: text("--vad-model")?, stt_model: text("--stt-model")?, stt_threads: num(&got, "--stt-threads")?, spk_model, spk_min_ms, params,
        keep: got.get("--keep").map(|v| v.parse::<usize>().map_err(|_| format!("--keep: {v:?} is not a number"))).transpose()?.unwrap_or(20), nap_ms: num(&got, "--nap-ms")?, die_with_parent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
    const ALL: &[&str] = &["--peer", "voice", "--slots", "512", "--key-cap", "128", "--val-cap", "65536", "--epoch", "1", "--spins", "1000000", "--depth", "32", "--device", "plughw:1,0", "--vad-model", "v.onnx", "--stt-model", "s.bin",
        "--vad-threshold", "0.5", "--pre-roll-ms", "300", "--hangover-ms", "600", "--min-speech-ms", "250", "--max-utterance-ms", "20000", "--stt-threads", "2", "--nap-ms", "20", "--keep", "20", "--ns", "voice", "--token-file", "t"];
    #[test]
    fn every_number_is_the_owners_and_the_peer_is_required() {
        assert!(parse(&args(&ALL)).is_ok());
        for o in ["--peer", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--device", "--vad-model", "--stt-model", "--vad-threshold", "--pre-roll-ms", "--hangover-ms", "--min-speech-ms", "--max-utterance-ms", "--stt-threads", "--nap-ms"] {
            let at = ALL.iter().position(|a| *a == o).unwrap();
            let mut a: Vec<&str> = ALL.to_vec(); a.drain(at..at + 2);
            assert!(parse(&args(&a)).is_err(), "{o} has no default");
        }
        assert!(parse(&args(&[&ALL[..], &["--listen", "127.0.0.1:0"]].concat())).is_err(), "an unknown option is refused: the peer is reached through a bridge");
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
        assert!(with(&["--spk-model", "w.onnx"]).is_err(), "the minimum is the owner's number: no default");
        assert!(with(&["--spk-model", "w.onnx", "--spk-min-ms", "soon"]).is_err());
    }
}
