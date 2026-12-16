//! The command line of graphlink-agent. The region numbers are the owner's (they must equal what the seat declared in its `peers` fact); the program paths default to the names on PATH.
use crate::agents::Bins;
use crate::peer::Numbers;
use std::collections::HashMap;

#[derive(Debug)]
pub struct Serve { pub peer: String, pub ns: String, pub numbers: Numbers, pub nap_ms: u64, pub die_with_parent: bool, pub token_file: Option<String>, pub bins: Bins }

const VALUED: [&str; 12] = ["--peer", "--ns", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--nap-ms", "--token-file", "--claude", "--opencode"];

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
    fn num<T: std::str::FromStr>(got: &HashMap<&str, &str>, o: &str) -> Result<T, String> {
        let v = got.get(o).ok_or_else(|| format!("missing {o} (no default: it is the owner's number)"))?;
        v.parse::<T>().map_err(|_| format!("{o}: {v:?} is not a number"))
    }
    let peer = got.get("--peer").filter(|v| !v.is_empty()).map(|v| v.to_string()).ok_or("missing --peer (no default: it is the owner's choice)")?;
    Ok(Serve {
        peer, ns: got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(|| "agent".into()),
        numbers: Numbers { slots: num(&got, "--slots")?, key_cap: num(&got, "--key-cap")?, val_cap: num(&got, "--val-cap")?, epoch: num(&got, "--epoch")?, spins: num(&got, "--spins")?, depth: num(&got, "--depth")? },
        nap_ms: num(&got, "--nap-ms")?, die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()),
        bins: Bins { claude: got.get("--claude").unwrap_or(&"claude").to_string(), opencode: got.get("--opencode").unwrap_or(&"opencode").to_string() },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> Vec<String> { ["--peer", "agent", "--slots", "4096", "--key-cap", "128", "--val-cap", "8192", "--epoch", "1", "--spins", "1000000", "--depth", "32", "--nap-ms", "200"].iter().map(|s| s.to_string()).collect() }
    #[test]
    fn the_namespace_is_agent_and_the_runners_are_found_on_path_unless_named() {
        let s = parse(&base()).unwrap();
        assert_eq!((s.ns.as_str(), s.bins.claude.as_str(), s.bins.opencode.as_str()), ("agent", "claude", "opencode"));
        let mut a = base(); a.extend(["--claude", "/opt/claude", "--ns", "agent.dev"].iter().map(|s| s.to_string()));
        let s = parse(&a).unwrap();
        assert_eq!((s.ns.as_str(), s.bins.claude.as_str()), ("agent.dev", "/opt/claude"));
    }
    #[test]
    fn a_number_that_is_missing_or_not_a_number_is_refused() {
        assert!(parse(&base()[2..]).unwrap_err().contains("--peer"));
        let mut a = base(); a.extend(["--nap-ms", "soon"].iter().map(|s| s.to_string()));
        assert!(parse(&a).unwrap_err().contains("--nap-ms"));
    }
}
