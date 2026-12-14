//! The command line of `graphlink-react serve`, the program the seat starts from its `peers` fact. Every number is the owner's and has no default (the regions' sizes must equal what the
//! seat declared), and so are the server and the model. The API key is never an option: `--key-env` names the environment variable that holds it.
use crate::peer::Numbers;
use serde_json::Value as J;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    /// The peer's name in the seat's `peers` fact (the regions are `/gl-<name>-ctl`, `-sc`, `-pc`).
    pub peer: String,
    /// The namespace this peer owns (`<ns>::Reply:<id>`, `<ns>::Chunk:<id>:<k>`).
    pub ns: String,
    /// The namespace of the OS peer whose `Shell:main` is the model's shell (no default: the seat's `peers` fact names it).
    pub os_ns: String,
    /// The `curl` executable.
    pub curl_bin: String,
    /// The server's base URL: calls go to `<base-url>/chat/completions`.
    pub base_url: String,
    pub model: String,
    /// The name of the environment variable that holds the API key. Absent: the server wants no key and no `Authorization` header is sent (the owner's explicit choice).
    pub key_env: Option<String>,
    pub numbers: Numbers,
    /// The nap between two turns of the loop, in milliseconds.
    pub nap_ms: u64,
    /// How long to wait, after a SIGTERM, for a curl to be gone, in milliseconds.
    pub term_wait_ms: u64,
    pub die_with_parent: bool,
    /// The file holding the token the seat made for this peer (`<data dir>/peers/<name>.token`).
    pub token_file: Option<String>,
    /// The seat door base URL (`http://127.0.0.1:<port>`): the reactor calls its `/mcp` tools for entity/pack ops when given.
    pub door_url: Option<String>,
    /// The file holding a door token the reactor may call `/mcp` with (the admin token).
    pub door_token_file: Option<String>,
    /// the four numbers of protocol v2 (docs/events-v2.md), all or none: with them this peer lists version 2 in its hello; none given, it speaks version 1 only
    pub v2: Option<graphlink_shm::v2::V2Params>,
    /// The `reasoning` object sent with every call, as JSON (e.g. `{"enabled": false}` to turn the model's hidden reasoning off). None = not sent.
    pub reasoning: Option<J>,
    /// The namespace of a connector peer (graphlink-claude, -anthropic, -openai) that answers every model call (`--connector-ns`): the calls go to it as `membrane::LlmRequest` nodes, not to a
    /// server by curl. Absent: the calls go to `--base-url` by curl.
    pub connector_ns: Option<String>,
}

const VALUED: [&str; 24] = ["--connector-ns", "--peer", "--ns", "--os-ns", "--curl-bin", "--base-url", "--model", "--key-env", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--nap-ms", "--term-wait-ms", "--token-file", "--door-url", "--door-token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes", "--reasoning"];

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
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    let reasoning = match got.get("--reasoning").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(s) => Some(serde_json::from_str::<J>(s).map_err(|e| format!("--reasoning: {e} (a JSON object, e.g. {{\"enabled\": false}})"))?),
        None => None,
    };
    Ok(Serve {
        v2, reasoning,
        connector_ns: got.get("--connector-ns").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        peer: text("--peer")?, ns: text("--ns")?, os_ns: text("--os-ns")?, curl_bin: text("--curl-bin")?, base_url: text("--base-url")?, model: text("--model")?,
        key_env: got.get("--key-env").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        numbers: Numbers { slots: num(&got, "--slots")?, key_cap: num(&got, "--key-cap")?, val_cap: num(&got, "--val-cap")?, epoch: num(&got, "--epoch")?, spins: num(&got, "--spins")?, depth: num(&got, "--depth")? },
        nap_ms: num(&got, "--nap-ms")?, term_wait_ms: num(&got, "--term-wait-ms")?, die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()),
        door_url: got.get("--door-url").filter(|v| !v.is_empty()).map(|v| v.to_string()),
        door_token_file: got.get("--door-token-file").filter(|v| !v.is_empty()).map(|v| v.to_string()),
    })
}

#[cfg(test)]
mod connector_tests {
    use super::*;
    fn args(extra: &[&str]) -> Vec<String> {
        let mut a: Vec<String> = "--peer p --ns mind --os-ns os --curl-bin curl --base-url http://x --model m --slots 8 --key-cap 128 --val-cap 4096 --epoch 1 --spins 10 --depth 4 --nap-ms 10 --term-wait-ms 10".split(' ').map(String::from).collect();
        a.extend(extra.iter().map(|s| s.to_string()));
        a
    }
    #[test]
    fn a_connector_namespace_is_optional_and_named_by_the_owner() {
        assert_eq!(parse(&args(&[])).unwrap().connector_ns, None, "no connector: the calls go to --base-url by curl");
        assert_eq!(parse(&args(&["--connector-ns", "claude"])).unwrap().connector_ns.as_deref(), Some("claude"));
    }
}
