//! The command line of graphlink-os. The region numbers default to the seat wizard's (and must equal what the seat declared in its `peers` fact). The namespace defaults to a
//! PER-HOST one (`os.<host>`): ownership is by namespace prefix, so several instances — on several machines, or several on one seat — must own different namespaces,
//! else they would all claim `os::Host:main` (docs/osgraph.md, "Several machines").
use crate::os;
use crate::peer::Numbers;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    /// The peer's name in the seat's `peers` fact (the regions are `/gl-<name>-ctl`, `-sc`, `-pc`): also unique per instance.
    pub peer: String,
    /// The namespace this peer owns; every id it publishes starts with `<ns>::`. No two instances may share one.
    pub ns: String,
    pub numbers: Numbers,
    /// The nap between two turns, in milliseconds: how often the host is looked at.
    pub nap_ms: u64,
    /// The most processes mapped in one turn: the owner's opt-in; None maps them all.
    pub max_procs: Option<usize>,
    /// The most managed processes at once: the owner's opt-in; an attach over it is refused. None: no limit.
    pub max_jobs: Option<usize>,
    /// The most bytes of one process's stdout (and of its stderr) that are published: a longer output is cut in the middle and says so. The owner's opt-in; None publishes it whole.
    pub out_cap: Option<usize>,
    pub die_with_parent: bool,
    /// The file holding the token the seat made for this peer (`<data dir>/peers/<name>.token`).
    pub token_file: Option<String>,
    /// the four numbers of protocol v2 (docs/events-v2.md), all or none: with them this peer lists version 2 in its hello; none given, it speaks version 1 only
    pub v2: Option<graphlink_shm::v2::V2Params>,
    /// how long one process may run before its group is SIGKILLed. The owner's opt-in; None: no limit.
    pub run_timeout_s: Option<f64>,
    /// how long a finished Process entity is kept for reading before it is retired. The owner's opt-in; None keeps it for ever.
    pub keep_finished_s: Option<f64>,
}

const VALUED: [&str; 19] = ["--out-cap", "--peer", "--ns", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--nap-ms", "--max-procs", "--max-jobs", "--token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes", "--run-timeout-s", "--keep-finished-s"];

/// The namespace an instance owns when `--ns` is not given: `os.<host>`, so that two machines (or two instances) are told apart by their ids alone.
pub fn default_ns() -> String { format!("os.{}", os::hostname()) }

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
    let ns = got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(default_ns);
    let opt_n = |o: &str| -> Result<Option<usize>, String> { got.get(o).filter(|v| !v.is_empty()).map(|v| v.parse::<usize>().map_err(|_| format!("{o}: {v:?} is not a number"))).transpose() };
    let opt_s = |o: &str, min_ok: bool| -> Result<Option<f64>, String> { got.get(o).filter(|v| !v.is_empty()).map(|v| v.parse::<f64>().ok().filter(|n| if min_ok { *n >= 0.0 } else { *n > 0.0 }).ok_or_else(|| format!("{o}: {v:?} must be a number of seconds{}", if min_ok { "" } else { " above zero" }))).transpose() };
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    let (max_procs, max_jobs, out_cap) = (opt_n("--max-procs")?, opt_n("--max-jobs")?, opt_n("--out-cap")?);
    let (run_timeout_s, keep_finished_s) = (opt_s("--run-timeout-s", false)?, opt_s("--keep-finished-s", true)?);
    Ok(Serve {
        v2, run_timeout_s, keep_finished_s,
        peer: text("--peer")?, ns, out_cap, max_jobs,
        numbers: Numbers { slots: num(&got, "--slots", 8192)?, key_cap: num(&got, "--key-cap", 128)?, val_cap: num(&got, "--val-cap", 4096)?, epoch: num(&got, "--epoch", 1)?, spins: num(&got, "--spins", 1_000_000)?, depth: num(&got, "--depth", 32)? },
        nap_ms: num(&got, "--nap-ms", 500)?, max_procs, die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Vec<String> { ["--peer", "os", "--slots", "4096", "--key-cap", "128", "--val-cap", "4096", "--epoch", "1", "--spins", "1000000", "--depth", "32", "--nap-ms", "1000"].iter().map(|s| s.to_string()).collect() }
    fn with(extra: &[&str]) -> Vec<String> { let mut a = base(); a.extend(extra.iter().map(|s| s.to_string())); a }

    #[test]
    fn the_namespace_defaults_to_a_per_host_one() {
        let s = parse(&base()).unwrap();
        assert_eq!(s.ns, format!("os.{}", os::hostname()));
        assert!(s.ns.starts_with("os."), "default ns is per host: {}", s.ns);
        assert_eq!(parse(&with(&["--ns", "os.laptop"])).unwrap().ns, "os.laptop");
    }

    #[test]
    fn every_limit_is_the_owners_opt_in_and_unset_means_no_limit() {
        let s = parse(&base()).unwrap();
        assert_eq!((s.max_procs, s.max_jobs, s.out_cap, s.run_timeout_s, s.keep_finished_s), (None, None, None, None, None));
        let s = parse(&with(&["--max-procs", "7", "--max-jobs", "4", "--out-cap", "1500", "--run-timeout-s", "12.5", "--keep-finished-s", "0"])).unwrap();
        assert_eq!((s.max_procs, s.max_jobs, s.out_cap, s.run_timeout_s, s.keep_finished_s), (Some(7), Some(4), Some(1500), Some(12.5), Some(0.0)));
        assert!(parse(&with(&["--run-timeout-s", "0"])).is_err(), "zero is not a timeout");
        assert!(parse(&with(&["--max-jobs", "x"])).is_err());
    }

    #[test]
    fn the_region_numbers_have_defaults_and_a_number_given_is_checked() {
        let without = |o: &str| { let mut a = base(); let i = a.iter().position(|x| x == o).unwrap(); a.drain(i..i + 2); a };
        assert_eq!(parse(&without("--nap-ms")).unwrap().nap_ms, 500);
        assert_eq!(parse(&without("--slots")).unwrap().numbers.slots, 8192);
        assert!(parse(&with(&["--slots", "many"])).is_err());
    }
}
