use std::collections::HashMap;
use std::str::FromStr;

use graphlink_jira::{serve_with, Extras, Opts};
use graphlink_os::peer::Numbers;
use graphlink_shm::v2::V2Params;
use graphlink_vault::Vault;

const USAGE: &str = "usage: graphlink-jira serve --peer <name> [--ns jira] --poll-ms <n> \
--timeout-ms <n> --max-watch <n> --max-results <n> --nap-ms <n> --slots <n> --key-cap <n> \
--val-cap <n> --epoch <n> --spins <n> --depth <n> [--token-file <f>] [--die-with-parent] \
[--queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>]";

fn main() {
    if let Err(e) = run() {
        eprintln!("graphlink-jira: {e}");
        std::process::exit(1);
    }
}

/// `--name value` pairs; a flag without a value maps to an empty string.
/// Unknown options are kept here and never read.
fn options(args: impl Iterator<Item = String>) -> Result<HashMap<String, String>, String> {
    let mut args = args.peekable();
    let mut found = HashMap::new();
    while let Some(arg) = args.next() {
        let Some(name) = arg.strip_prefix("--") else {
            return Err(format!("unexpected argument {arg}\n{USAGE}"));
        };
        let value = args.next_if(|v| !v.starts_with("--")).unwrap_or_default();
        found.insert(name.to_string(), value);
    }
    Ok(found)
}

fn text<'a>(options: &'a HashMap<String, String>, name: &str) -> Result<&'a str, String> {
    options
        .get(name)
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("--{name} is required\n{USAGE}"))
}

fn number<T: FromStr>(options: &HashMap<String, String>, name: &str) -> Result<T, String> {
    let value = text(options, name)?;
    value
        .parse()
        .map_err(|_| format!("--{name}: not a valid number: {value}"))
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("serve") {
        return Err(USAGE.to_string());
    }
    let o = options(args)?;
    let peer = text(&o, "peer")?;
    let ns = o.get("ns").map(String::as_str).unwrap_or("jira");
    let opts = Opts {
        poll_ms: number(&o, "poll-ms")?,
        max_watch: number(&o, "max-watch")?,
        max_results: number(&o, "max-results")?,
        nap_ms: number(&o, "nap-ms")?,
        timeout_ms: number(&o, "timeout-ms")?,
    };
    let numbers = Numbers {
        slots: number(&o, "slots")?,
        key_cap: number(&o, "key-cap")?,
        val_cap: number(&o, "val-cap")?,
        epoch: number(&o, "epoch")?,
        spins: number(&o, "spins")?,
        depth: number(&o, "depth")?,
    };
    let token = match o.get("token-file") {
        None => None,
        Some(_) => {
            let path = text(&o, "token-file")?;
            let token = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read the token file {path}: {e}"))?;
            Some(token.trim().to_string())
        }
    };
    let extras = Extras {
        token,
        die_with_parent: o.contains_key("die-with-parent"),
        v2: V2Params::parse(&|name| o.get(name.trim_start_matches("--")).cloned())?,
    };
    let vault = Vault::open().map_err(|e| format!("{e:?}"))?;
    serve_with(peer, ns, &numbers, opts, vault, extras)
}
