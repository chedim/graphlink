//! The command line of `graphlink-claude serve`, the program the seat starts from its `peers` fact. Every flag but `--peer` has a default (the regions' sizes must
//! equal what the seat declared). The API key is never an option: it is the environment variable `ANTHROPIC_API_KEY` of this process.
use crate::handler::Auth;
use crate::peer::Numbers;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    /// The peer's name in the seat's `peers` fact (the regions are `/gl-<name>-ctl`, `-sc`, `-pc`).
    pub peer: String,
    /// The namespace this peer owns (`<ns>::Reply:<id>`, `<ns>::Chunk:<id>:<k>`).
    pub ns: String,
    /// The `claude` executable.
    pub claude_bin: String,
    /// The model alias handed to the CLI as `--model`.
    pub model: String,
    /// How the CLI authenticates: the API key (the default) or its own login (only when named).
    pub auth: Auth,
    pub numbers: Numbers,
    /// The nap between two turns of the loop, in milliseconds.
    pub nap_ms: u64,
    /// How long to wait, after a SIGTERM, for a child to be gone, in milliseconds.
    pub term_wait_ms: u64,
    pub die_with_parent: bool,
    /// The file holding the token the seat made for this peer (`<data dir>/peers/<name>.token`).
    pub token_file: Option<String>,
    /// the four numbers of protocol v2 (docs/events-v2.md), all or none: with them this peer lists version 2 in its hello; none given, it speaks version 1 only
    pub v2: Option<graphlink_shm::v2::V2Params>,
}

const VALUED: [&str; 18] = ["--peer", "--ns", "--claude-bin", "--model", "--auth", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--nap-ms", "--term-wait-ms", "--token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes"];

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
    let text_or = |o: &str, d: &str| -> Result<String, String> { match got.get(o) { Some(v) if !v.is_empty() => Ok(v.to_string()), Some(_) => Err(format!("{o} is empty")), None => Ok(d.to_string()) } };
    let text = |o: &str| got.get(o).filter(|v| !v.is_empty()).map(|v| v.to_string()).ok_or_else(|| format!("missing {o} (no default: it is the owner's choice)"));
    fn num<T: std::str::FromStr>(got: &HashMap<&str, &str>, o: &str, d: T) -> Result<T, String> {
        match got.get(o) { None => Ok(d), Some(v) => v.parse::<T>().map_err(|_| format!("{o}: {v:?} is not a number")) }
    }
    let auth = match got.get("--auth").copied() {
        None | Some("api_key") => Auth::ApiKey,
        Some("login") => Auth::Login,
        Some(other) => return Err(format!("--auth: {other:?} is not api_key or login")),
    };
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    Ok(Serve {
        v2,
        peer: text("--peer")?, ns: text_or("--ns", "claude")?, claude_bin: text_or("--claude-bin", "claude")?, model: text_or("--model", "sonnet")?, auth,
        numbers: Numbers { slots: num(&got, "--slots", 2048)?, key_cap: num(&got, "--key-cap", 128)?, val_cap: num(&got, "--val-cap", 65536)?, epoch: num(&got, "--epoch", 1)?, spins: num(&got, "--spins", 1_000_000)?, depth: num(&got, "--depth", 32)? },
        nap_ms: num(&got, "--nap-ms", 500)?, term_wait_ms: num(&got, "--term-wait-ms", 5000)?, die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()),
    })
}
