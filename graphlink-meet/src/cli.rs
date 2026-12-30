//! The command line of graphlink-meet. The region numbers are the owner's: none has a default.
use crate::Config;
use std::collections::HashMap;

#[derive(Debug)]
pub struct Serve {
    pub peer: String,
    pub ns: String,
    pub nap_ms: u64,
    pub die_with_parent: bool,
    pub token_file: Option<String>,
    pub config: Config,
    pub v2: graphlink_shm::v2::V2Params,
}

const VALUED: [&str; 13] = ["--mic-source", "--speaker-sink", "--chrome", "--profile", "--keep", "--peer", "--ns", "--nap-ms", "--token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes"];

pub fn parse(args: &[String]) -> Result<Serve, String> {
    let mut got: HashMap<&str, &str> = HashMap::new();
    let (mut die_with_parent, mut headed) = (false, false);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--die-with-parent" { die_with_parent = true; i += 1; continue; }
        if a == "--headed" { headed = true; i += 1; continue; }
        let Some(opt) = VALUED.iter().find(|o| **o == a) else { return Err(format!("unknown option {a}")) };
        let Some(v) = args.get(i + 1) else { return Err(format!("{opt} needs a value")) };
        got.insert(opt, v);
        i += 2;
    }
    let text = |o: &str| got.get(o).filter(|v| !v.is_empty()).map(|v| v.to_string());
    let num = |o: &str| -> Result<Option<u64>, String> { got.get(o).map(|v| v.parse::<u64>().map_err(|_| format!("{o}: {v:?} is not a number"))).transpose() };
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?.ok_or_else(|| format!("missing {} (the four options of v2 go together; no default, they are the owner's numbers)", graphlink_shm::v2::OPTIONS.join(", ")))?;
    Ok(Serve {
        v2, peer: text("--peer").ok_or("missing --peer (no default: it is the owner's choice)")?, ns: text("--ns").unwrap_or_else(|| "meet".into()),
        nap_ms: num("--nap-ms")?.unwrap_or(500), die_with_parent, token_file: text("--token-file"),
        config: Config { chrome: text("--chrome"), profile: text("--profile"), headed, mic_source: text("--mic-source"), speaker_sink: text("--speaker-sink"), keep: num("--keep")?.map(|n| n as usize), also_allow: None },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
    const V2: [&str; 8] = ["--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"];

    #[test]
    fn the_version_2_options_are_required_like_every_peers() {
        let mut a = v(&["--peer", "p"]); a.extend(v(&V2));
        assert_eq!(parse(&a).unwrap().v2.window, 64);
        assert!(parse(&a[..2].to_vec()).unwrap_err().contains("--queue-bytes"), "the numbers have no default");
    }

    #[test]
    fn the_sound_devices_are_the_owners() {
        let mut a = v(&["--peer", "p", "--mic-source", "memo_mic", "--speaker-sink", "out"]); a.extend(v(&V2));
        let s = parse(&a).unwrap();
        assert_eq!((s.config.mic_source.as_deref(), s.config.speaker_sink.as_deref()), (Some("memo_mic"), Some("out")));
    }

    #[test]
    fn the_profile_the_window_and_the_keep_are_the_owners() {
        let mut a = v(&["--peer", "p", "--profile", "/x/y", "--headed", "--keep", "30"]); a.extend(v(&V2));
        let s = parse(&a).unwrap();
        assert_eq!((s.config.profile.as_deref(), s.config.headed, s.config.keep, s.ns.as_str()), (Some("/x/y"), true, Some(30), "meet"));
        let mut b = v(&["--peer", "p"]); b.extend(v(&V2));
        let s = parse(&b).unwrap();
        assert_eq!((s.config.profile, s.config.headed, s.config.keep), (None, false, None));
    }
}
