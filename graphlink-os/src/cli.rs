//! The command line of graphlink-os. The region numbers are the owner's (they must equal what the seat declared in its `peers` fact). The namespace defaults to a
//! PER-HOST one (`os.<host>`): ownership is by namespace prefix, so several instances — on several machines, or several on one seat — must own different namespaces,
//! else they would all claim `os::Host:main` (docs/osgraph.md, "Several machines").
use crate::os;
use crate::peer::Numbers;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, PartialEq)]
pub struct Serve {
    /// The peer's name in the seat's `peers` fact (the regions are `/gl-<name>-ctl`, `-sc`, `-pc`): also unique per instance.
    pub peer: String,
    /// The namespace this peer owns; every id it publishes starts with `<ns>::`. No two instances may share one.
    pub ns: String,
    pub numbers: Numbers,
    /// The nap between two turns, in milliseconds: how often the host is looked at.
    pub nap_ms: u64,
    /// The most processes mapped in one turn (a bounded collection): a host with more is capped, and the cap is reported.
    pub max_procs: usize,
    /// The most bytes of one shell line's stdout (and of its stderr) that are published: a longer output is cut in the middle and says so. The owner's number, no default.
    pub shell_cap: usize,
    pub die_with_parent: bool,
    /// The file holding the token the seat made for this peer (`<data dir>/peers/<name>.token`).
    pub token_file: Option<String>,
    /// the four numbers of protocol v2 (docs/events-v2.md), all or none: with them this peer lists version 2 in its hello; none given, it speaks version 1 only
    pub v2: Option<graphlink_shm::v2::V2Params>,
    /// how long one shell line may run before its processes are signalled (so a line that never ends does not leave the seat waiting for ever). The owner's number; 60 when not given.
    pub line_timeout_s: f64,
    /// filesystem roots to project as `File:`/`Dir:` entities (read-only): `<path>[:<depth>]`, from repeated `--fs-root`. Empty: no fs source.
    pub fs_roots: Vec<(PathBuf, usize)>,
}

const VALUED: [&str; 17] = ["--shell-cap", "--peer", "--ns", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--nap-ms", "--max-procs", "--token-file", "--queue-bytes", "--window", "--stall-s", "--reassembly-bytes", "--line-timeout-s"];

/// The namespace an instance owns when `--ns` is not given: `os.<host>`, so that two machines (or two instances) are told apart by their ids alone.
pub fn default_ns() -> String { format!("os.{}", os::hostname()) }

pub fn parse(args: &[String]) -> Result<Serve, String> {
    let mut got: HashMap<&str, &str> = HashMap::new();
    let mut die_with_parent = false;
    let mut fs_roots: Vec<(PathBuf, usize)> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--die-with-parent" { die_with_parent = true; i += 1; continue; }
        if a == "--fs-root" { let Some(v) = args.get(i + 1) else { return Err("--fs-root needs a value".to_string()) }; fs_roots.push(crate::os::fs::Fs::parse_root(v)?); i += 2; continue; }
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
    let ns = got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(default_ns);
    let max_procs = match got.get("--max-procs").filter(|v| !v.is_empty()) { Some(v) => v.parse::<usize>().map_err(|_| format!("--max-procs: {v:?} is not a number"))?, None => 512 };
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    let line_timeout_s = match got.get("--line-timeout-s").filter(|v| !v.is_empty()) { Some(v) => v.parse::<f64>().ok().filter(|n| *n > 0.0).ok_or_else(|| format!("--line-timeout-s: {v:?} must be a number of seconds above zero"))?, None => 60.0 };
    Ok(Serve {
        v2, line_timeout_s,
        peer: text("--peer")?, ns, shell_cap: num(&got, "--shell-cap")?,
        numbers: Numbers { slots: num(&got, "--slots")?, key_cap: num(&got, "--key-cap")?, val_cap: num(&got, "--val-cap")?, epoch: num(&got, "--epoch")?, spins: num(&got, "--spins")?, depth: num(&got, "--depth")? },
        nap_ms: num(&got, "--nap-ms")?, max_procs, die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()), fs_roots,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Vec<String> { ["--peer", "os", "--slots", "4096", "--key-cap", "128", "--val-cap", "4096", "--epoch", "1", "--spins", "1000000", "--depth", "32", "--nap-ms", "1000", "--shell-cap", "1500"].iter().map(|s| s.to_string()).collect() }

    #[test]
    fn the_namespace_defaults_to_a_per_host_one() {
        let s = parse(&base()).unwrap();
        assert_eq!(s.ns, format!("os.{}", os::hostname()));
        assert!(s.ns.starts_with("os."), "default ns is per host: {}", s.ns);
        assert_eq!(s.max_procs, 512);
    }

    #[test]
    fn an_explicit_namespace_wins() {
        let mut a = base(); a.extend(["--ns", "os.laptop"].iter().map(|s| s.to_string()));
        assert_eq!(parse(&a).unwrap().ns, "os.laptop");
        let mut b = base(); b.extend(["--max-procs", "7"].iter().map(|s| s.to_string()));
        assert_eq!(parse(&b).unwrap().max_procs, 7);
    }

    #[test]
    fn the_line_timeout_defaults_to_a_minute_and_takes_a_number() {
        assert_eq!(parse(&base()).unwrap().line_timeout_s, 60.0);
        let mut a = base(); a.extend(["--line-timeout-s", "12.5"].iter().map(|s| s.to_string()));
        assert_eq!(parse(&a).unwrap().line_timeout_s, 12.5);
        let mut b = base(); b.extend(["--line-timeout-s", "0"].iter().map(|s| s.to_string()));
        assert!(parse(&b).is_err(), "zero is not a timeout");
    }

    #[test]
    fn fs_roots_are_repeatable_paths_with_optional_depth() {
        let mut a = base();
        a.extend(["--fs-root", "/tmp/x", "--fs-root", "/tmp/y:0"].iter().map(|s| s.to_string()));
        let s = parse(&a).unwrap();
        let got: Vec<(String, usize)> = s.fs_roots.iter().map(|(p, d)| (p.to_string_lossy().to_string(), *d)).collect();
        assert_eq!(got, vec![("/tmp/x".to_string(), 2), ("/tmp/y".to_string(), 0)]);
        assert!(parse(&base()).unwrap().fs_roots.is_empty(), "no flag, no fs source");
    }

    #[test]
    fn the_shell_cap_has_no_default() {
        let mut a = base(); a.retain(|x| x != "--shell-cap" && x != "1500");
        assert!(parse(&a).is_err(), "the cap on a line's published output is the owner's number");
        assert_eq!(parse(&base()).unwrap().shell_cap, 1500);
    }

    #[test]
    fn the_region_numbers_have_no_default() {
        let mut a = base(); a.retain(|x| x != "--nap-ms" && x != "1000");
        assert!(parse(&a).is_err());
        let mut b = base();
        b.retain(|x| x != "--slots" && x != "4096");
        assert!(parse(&b).is_err(), "the region numbers are the owner's");
    }
}
