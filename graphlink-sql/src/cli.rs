//! The command line of graphlink-sql. The region numbers and the database file are the owner's: none has a default.
use crate::peer::Numbers;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    pub peer: String,
    pub ns: String,
    pub db: String,
    pub mode: String,
    pub numbers: Numbers,
    pub nap_ms: u64,
    pub die_with_parent: bool,
    pub token_file: Option<String>,
    pub v2: Option<graphlink_shm::v2::V2Params>,
    /// how long SQLite waits on a lock: the owner's opt-in; None waits until the lock is free
    pub busy_timeout_ms: Option<u64>,
    /// how many statement texts the cache holds: the owner's opt-in; None keeps every text
    pub cache_statements: Option<usize>,
}

const VALUED: [&str; 18] = ["--busy-timeout-ms", "--cache-statements", "--peer", "--ns", "--db", "--mode", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--nap-ms", "--token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes"];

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
    let mode = got.get("--mode").copied().unwrap_or("ro");
    if mode != "ro" && mode != "rw" { return Err(format!("--mode is ro or rw (it was {mode:?})")); }
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    let opt = |o: &str| -> Result<Option<u64>, String> { got.get(o).map(|v| v.parse::<u64>().map_err(|_| format!("{o}: {v:?} is not a whole number"))).transpose() };
    Ok(Serve {
        busy_timeout_ms: opt("--busy-timeout-ms")?, cache_statements: opt("--cache-statements")?.map(|n| n as usize),
        v2, peer: text("--peer")?, ns: got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(|| "sql".into()), db: text_or("--db", ":memory:")?, mode: got.get("--mode").map(|v| v.to_string()).unwrap_or_else(|| "ro".into()),
        numbers: Numbers { slots: num(&got, "--slots", 256)?, key_cap: num(&got, "--key-cap", 128)?, val_cap: num(&got, "--val-cap", 65536)?, epoch: num(&got, "--epoch", 1)?, spins: num(&got, "--spins", 1_000_000)?, depth: num(&got, "--depth", 32)? },
        nap_ms: num(&got, "--nap-ms", 500)?, die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_busy_timeout_and_the_statement_cache_are_the_owners_opt_in_and_unset_means_no_limit() {
        let base: Vec<String> = ["--peer", "p", "--db", "/tmp/x.db", "--slots", "1", "--key-cap", "128", "--val-cap", "9", "--epoch", "1", "--spins", "1", "--depth", "32", "--nap-ms", "5"].iter().map(|s| s.to_string()).collect();
        let none = parse(&base).unwrap();
        assert_eq!((none.busy_timeout_ms, none.cache_statements), (None, None));
        let mut a = base.clone(); a.extend(["--busy-timeout-ms", "250", "--cache-statements", "8"].iter().map(|s| s.to_string()));
        let some = parse(&a).unwrap();
        assert_eq!((some.busy_timeout_ms, some.cache_statements), (Some(250), Some(8)));
    }

    #[test]
    fn the_version_2_options_are_taken_like_every_peers() {
        let a: Vec<String> = ["--peer", "p", "--db", "/tmp/x.db", "--slots", "1", "--key-cap", "128", "--val-cap", "9", "--epoch", "1", "--spins", "1", "--depth", "32", "--nap-ms", "5", "--queue-bytes", "1048576", "--window", "64", "--stall-s", "600", "--reassembly-bytes", "4194304"].iter().map(|s| s.to_string()).collect();
        assert!(parse(&a).unwrap().v2.is_some(), "the four numbers make the link version 2");
    }
}
