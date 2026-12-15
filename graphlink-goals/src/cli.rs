//! The command line of graphlink-goals. The region numbers and the store path are the owner's (they must equal what the seat's
//! `peers` fact declares, except the store, which is ours). The namespace defaults to `goals`.
use crate::peer::Numbers;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    /// The peer's name in the seat's `peers` fact (the regions are `/gl-<name>-ctl`, `-sc`, `-pc`).
    pub peer: String,
    /// The namespace this peer owns; every id it stores starts with `<ns>::`.
    pub ns: String,
    pub numbers: Numbers,
    /// The JSON file the rows live in (written atomically, read at start).
    pub store: String,
    pub nap_ms: u64,
    pub die_with_parent: bool,
    /// The file holding the token the seat made for this peer (`<data dir>/peers/<name>.token`).
    pub token_file: Option<String>,
    /// the four numbers of protocol v2, all or none
    pub v2: Option<graphlink_shm::v2::V2Params>,
    /// The curl executable used for model calls and door calls.
    pub curl_bin: String,
    /// The OpenAI-compatible base URL (`<base>/chat/completions`); with `model`, the module runs planner/worker turns.
    pub base_url: Option<String>,
    pub model: Option<String>,
    /// The environment variable holding the model API key; absent means no key and no Authorization header.
    pub key_env: Option<String>,
    /// The seat door base URL (`http://127.0.0.1:<port>`): worker tools call its `/mcp`.
    pub door_url: Option<String>,
    /// The file holding a door token (the admin token).
    pub door_token_file: Option<String>,
    /// How many worker tasks may run at once.
    pub pool: u32,
    /// The most tool rounds one worker turn may use.
    pub max_rounds: u32,
    /// The namespace of a connector peer (graphlink-claude, -anthropic, -openai): with it every model call goes to that peer as nodes over the link (`membrane::LlmRequest`), and
    /// `--base-url` / `--model` are not needed. Absent: the calls go to `--base-url` by curl.
    pub connector_ns: Option<String>,
}

const VALUED: [&str; 24] = [
    "--connector-ns",
    "--peer", "--ns", "--store", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth",
    "--nap-ms", "--token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes",
    "--curl-bin", "--base-url", "--model", "--key-env", "--door-url", "--door-token-file", "--pool", "--max-rounds",
];

pub fn default_ns() -> String { "goals".into() }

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
    fn optnum<T: std::str::FromStr>(got: &HashMap<&str, &str>, o: &str, default: T) -> Result<T, String> {
        match got.get(o) { Some(v) => v.parse::<T>().map_err(|_| format!("{o}: {v:?} is not a number")), None => Ok(default) }
    }
    let ns = got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(default_ns);
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    Ok(Serve {
        v2,
        peer: text("--peer")?,
        ns,
        store: text("--store")?,
        numbers: Numbers {
            slots: num(&got, "--slots")?,
            key_cap: num(&got, "--key-cap")?,
            val_cap: num(&got, "--val-cap")?,
            epoch: num(&got, "--epoch")?,
            spins: num(&got, "--spins")?,
            depth: num(&got, "--depth")?,
        },
        nap_ms: num(&got, "--nap-ms")?,
        die_with_parent,
        token_file: got.get("--token-file").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        curl_bin: got.get("--curl-bin").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(|| "curl".into()),
        base_url: got.get("--base-url").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        model: got.get("--model").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        key_env: got.get("--key-env").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        door_url: got.get("--door-url").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        door_token_file: got.get("--door-token-file").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        pool: optnum(&got, "--pool", 3)?,
        max_rounds: optnum(&got, "--max-rounds", 8)?,
        connector_ns: got.get("--connector-ns").filter(|v| !v.is_empty()).map(|v| v.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Vec<String> {
        ["--peer", "memo-goals", "--store", "/tmp/goals.json", "--slots", "2048", "--key-cap", "128", "--val-cap", "65536", "--epoch", "1", "--spins", "1000000", "--depth", "32", "--nap-ms", "200"]
            .iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_namespace_defaults_to_goals_and_an_explicit_one_wins() {
        assert_eq!(parse(&base()).unwrap().ns, "goals");
        let mut a = base(); a.extend(["--ns", "mygoals"].iter().map(|s| s.to_string()));
        assert_eq!(parse(&a).unwrap().ns, "mygoals");
    }

    #[test]
    fn the_store_and_region_numbers_have_no_defaults() {
        let mut a = base(); a.retain(|x| x != "--store" && x != "/tmp/goals.json");
        assert!(parse(&a).is_err(), "the store path is the owner's");
        let mut b = base(); b.retain(|x| x != "--slots" && x != "2048");
        assert!(parse(&b).is_err(), "the region numbers are the owner's");
    }
}
