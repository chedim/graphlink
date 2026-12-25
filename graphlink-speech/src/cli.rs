//! The command line of graphlink-speech. Every number is the owner's (docs/speech-peer.md); `--keep` is 20 as in the voice peer.
use crate::peer::Numbers;
use std::collections::HashMap;

/// A voice: its name and the file it is made from (`<name>=<file>`).
pub type Named = (String, String);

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
    pub aplay: String,
    pub espeak: String,
    pub piper: Vec<Named>,
    pub kokoro_model: Option<String>,
    pub kokoro_tokens: Option<String>,
    pub kokoro_voices: Vec<Named>,
    pub keep: usize,
    pub max_chars: Option<usize>,
    pub nap_ms: u64,
    pub die_with_parent: bool,
}

const VALUED: &[&str] = &["--peer", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes", "--token-file", "--ns", "--device", "--aplay", "--espeak", "--piper", "--kokoro-model", "--kokoro-tokens", "--kokoro-voice",
    "--keep", "--max-chars", "--nap-ms"];

fn named(o: &str, v: &str) -> Result<Named, String> {
    match v.split_once('=') { Some((n, f)) if !n.is_empty() && !f.is_empty() => Ok((n.to_string(), f.to_string())), _ => Err(format!("{o}: {v:?} is <name>=<file>")) }
}

pub fn parse(args: &[String]) -> Result<Serve, String> {
    let mut got: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut die_with_parent = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--die-with-parent" { die_with_parent = true; i += 1; continue; }
        let Some(opt) = VALUED.iter().find(|o| **o == a) else { return Err(format!("unknown option {a}")) };
        let Some(v) = args.get(i + 1) else { return Err(format!("{opt} needs a value")) };
        got.entry(opt).or_default().push(v);
        i += 2;
    }
    let one = |o: &str| got.get(o).and_then(|v| v.last()).map(|v| v.to_string());
    let text = |o: &str| one(o).filter(|v| !v.is_empty()).ok_or_else(|| format!("missing {o} (no default: it is the owner's choice)"));
    let number = |o: &str| -> Result<Option<u64>, String> { one(o).map(|v| v.parse::<u64>().map_err(|_| format!("{o}: {v:?} is not a number"))).transpose() };
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| one(o))?;
    let num = |o: &str| -> Result<u64, String> { number(o)?.ok_or_else(|| format!("missing {o} (no default: it is the owner's number)")) };
    let numbers = Numbers { slots: num("--slots")?, key_cap: num("--key-cap")? as u32, val_cap: num("--val-cap")? as u32, epoch: num("--epoch")?, spins: num("--spins")?, depth: num("--depth")? as usize };
    let pairs = |o: &str| got.get(o).map(|v| v.iter().map(|x| named(o, x)).collect::<Result<Vec<_>, _>>()).transpose().map(|v| v.unwrap_or_default());
    let (kokoro_model, kokoro_tokens, kokoro_voices) = (one("--kokoro-model"), one("--kokoro-tokens"), pairs("--kokoro-voice")?);
    if !kokoro_voices.is_empty() && (kokoro_model.is_none() || kokoro_tokens.is_none()) { return Err("--kokoro-voice needs --kokoro-model and --kokoro-tokens".into()); }
    Ok(Serve {
        peer: text("--peer")?, numbers, token_file: one("--token-file"), v2, ns: one("--ns").filter(|v| !v.is_empty()).unwrap_or_else(|| "speech".into()), device: text("--device")?, aplay: text("--aplay")?, espeak: text("--espeak")?,
        piper: pairs("--piper")?, kokoro_model, kokoro_tokens, kokoro_voices, keep: number("--keep")?.map(|n| n as usize).unwrap_or(20), max_chars: number("--max-chars")?.map(|n| n as usize),
        nap_ms: number("--nap-ms")?.ok_or("missing --nap-ms (no default: it is the owner's number)")?, die_with_parent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
    const ALL: &[&str] = &["--peer", "speech", "--slots", "512", "--key-cap", "128", "--val-cap", "65536", "--epoch", "1", "--spins", "1000000", "--depth", "32", "--device", "plughw:1,0", "--aplay", "aplay", "--espeak", "espeak-ng", "--nap-ms", "20"];

    #[test]
    fn the_owners_choices_have_no_default_but_the_namespace_and_keep() {
        let ok = parse(&args(ALL)).unwrap();
        assert_eq!((ok.ns.as_str(), ok.keep, ok.max_chars), ("speech", 20, None), "no length limit of its own");
        for o in ["--device", "--aplay", "--espeak", "--nap-ms", "--peer", "--slots", "--val-cap"] {
            let at = ALL.iter().position(|a| *a == o).unwrap();
            let mut a: Vec<&str> = ALL.to_vec(); a.drain(at..at + 2);
            assert!(parse(&args(&a)).is_err(), "{o} has no default");
        }
        assert!(parse(&args(&[ALL, &["--nope", "x"]].concat())).is_err(), "an unknown option is refused");
        assert_eq!(parse(&args(&[ALL, &["--max-chars", "300"]].concat())).unwrap().max_chars, Some(300));
    }

    #[test]
    fn the_four_numbers_of_version_2_come_all_or_none() {
        assert_eq!(parse(&args(ALL)).unwrap().v2, None);
        assert!(parse(&args(&[ALL, &["--queue-bytes", "1048576", "--window", "64", "--stall-s", "600", "--reassembly-bytes", "1099511627776"]].concat())).unwrap().v2.is_some());
        assert!(parse(&args(&[ALL, &["--window", "64"]].concat())).is_err(), "some of the four is refused");
    }

    #[test]
    fn voices_are_name_equals_file_and_repeat() {
        let p = parse(&args(&[ALL, &["--piper", "a=a.onnx", "--piper", "b=b.onnx", "--kokoro-model", "k.onnx", "--kokoro-tokens", "t.json", "--kokoro-voice", "memo=h.bin"]].concat())).unwrap();
        assert_eq!(p.piper, vec![("a".to_string(), "a.onnx".to_string()), ("b".to_string(), "b.onnx".to_string())]);
        assert_eq!(p.kokoro_voices, vec![("memo".to_string(), "h.bin".to_string())]);
        assert!(parse(&args(&[ALL, &["--piper", "a.onnx"]].concat())).is_err(), "a voice is <name>=<file>");
        assert!(parse(&args(&[ALL, &["--kokoro-voice", "memo=h.bin"]].concat())).is_err(), "Kokoro voices need its model and its tokens");
    }
}
