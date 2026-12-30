//! The command line of graphlink-browser. The region numbers are the owner's: none has a default.
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    pub peer: String,
    pub ns: String,
    pub nap_ms: u64,
    pub die_with_parent: bool,
    pub token_file: Option<String>,
    /// the browser binary: `--chrome`, else the CHROME environment variable, else the usual names on PATH (decided when the first tab opens)
    pub chrome: Option<String>,
    pub v2: graphlink_shm::v2::V2Params,
}

const VALUED: [&str; 9] = ["--chrome", "--peer", "--ns", "--nap-ms", "--token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes"];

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
    fn num<T: std::str::FromStr>(got: &HashMap<&str, &str>, o: &str, d: T) -> Result<T, String> {
        match got.get(o) { None => Ok(d), Some(v) => v.parse::<T>().map_err(|_| format!("{o}: {v:?} is not a number")) }
    }
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?.ok_or_else(|| format!("missing {} (the four options of v2 go together; no default, they are the owner's numbers)", graphlink_shm::v2::OPTIONS.join(", ")))?;
    Ok(Serve {
        v2, peer: text("--peer")?, ns: got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(|| "browser".into()),
        nap_ms: num(&got, "--nap-ms", 500)?, die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()), chrome: got.get("--chrome").filter(|v| !v.is_empty()).map(|v| v.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_version_2_options_are_required_like_every_peers() {
        let a: Vec<String> = ["--peer", "p", "--nap-ms", "5", "--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"].iter().map(|s| s.to_string()).collect();
        assert_eq!(parse(&a).unwrap().v2.window, 64);
        assert_eq!(parse(&a).unwrap().chrome, None);
        assert!(parse(&a[..4].to_vec()).unwrap_err().contains("--queue-bytes"), "the numbers have no default");
    }
}
