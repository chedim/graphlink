//! The command line of graphlink-render. The region numbers are the owner's: none has a default.
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    pub peer: String,
    pub ns: String,
    pub nap_ms: u64,
    pub die_with_parent: bool,
    pub token_file: Option<String>,
    pub v2: graphlink_shm::v2::V2Params,
}

const VALUED: [&str; 8] = ["--peer", "--ns", "--nap-ms", "--token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes"];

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
    let nap_ms = match got.get("--nap-ms") { None => 100, Some(v) => v.parse::<u64>().map_err(|_| format!("--nap-ms: {v:?} is not a number"))? };
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?.ok_or_else(|| format!("missing {} (the four options of v2 go together; no default, they are the owner's numbers)", graphlink_shm::v2::OPTIONS.join(", ")))?;
    Ok(Serve { v2, peer: text("--peer")?, ns: got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(|| "render".into()), nap_ms, die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()) })
}
