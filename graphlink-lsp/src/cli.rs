//! The command line of graphlink-lsp (docs/lsp.md). The region numbers are the owner's (they must equal what the seat declared in its `peers` fact); there is no option that names a language server:
//! the seat connects them as entities.
use graphlink_os::peer::Numbers;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub struct Serve {
    pub peer: String,
    pub ns: String,
    pub numbers: Numbers,
    pub nap_ms: u64,
    /// the most files watched at once (a bounded collection). The owner's number, no default.
    pub max_docs: usize,
    pub root: Option<String>,
    pub die_with_parent: bool,
    pub token_file: Option<String>,
    pub v2: Option<graphlink_shm::v2::V2Params>,
}

const VALUED: [&str; 15] = ["--peer", "--ns", "--slots", "--key-cap", "--val-cap", "--epoch", "--spins", "--depth", "--nap-ms", "--max-docs", "--root", "--token-file", "--queue-bytes", "--window", "--stall-s"];
const VALUED_V2: [&str; 1] = ["--reassembly-bytes"];

pub fn parse(args: &[String]) -> Result<Serve, String> {
    let mut got: HashMap<&str, &str> = HashMap::new();
    let mut die_with_parent = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--die-with-parent" { die_with_parent = true; i += 1; continue; }
        let Some(opt) = VALUED.iter().chain(VALUED_V2.iter()).find(|o| **o == a) else { return Err(format!("unknown option {a}")) };
        let Some(v) = args.get(i + 1) else { return Err(format!("{opt} needs a value")) };
        got.insert(opt, v);
        i += 2;
    }
    fn num<T: std::str::FromStr>(got: &HashMap<&str, &str>, o: &str) -> Result<T, String> {
        let v = got.get(o).ok_or_else(|| format!("missing {o} (no default: it is the owner's number)"))?;
        v.parse::<T>().map_err(|_| format!("{o}: {v:?} is not a number"))
    }
    let peer = got.get("--peer").filter(|v| !v.is_empty()).map(|v| v.to_string()).ok_or("missing --peer (no default: it is the owner's choice)")?;
    let ns = got.get("--ns").filter(|v| !v.is_empty()).map(|v| v.to_string()).unwrap_or_else(|| "lsp".to_string());
    let v2 = graphlink_shm::v2::V2Params::parse(&|o| got.get(o).map(|v| v.to_string()))?;
    Ok(Serve {
        v2, peer, ns, max_docs: num(&got, "--max-docs")?,
        numbers: Numbers { slots: num(&got, "--slots")?, key_cap: num(&got, "--key-cap")?, val_cap: num(&got, "--val-cap")?, epoch: num(&got, "--epoch")?, spins: num(&got, "--spins")?, depth: num(&got, "--depth")? },
        nap_ms: num(&got, "--nap-ms")?, root: got.get("--root").map(|v| v.to_string()), die_with_parent, token_file: got.get("--token-file").map(|v| v.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Vec<String> { ["--peer", "lsp", "--slots", "4096", "--key-cap", "256", "--val-cap", "16384", "--epoch", "1", "--spins", "1000000", "--depth", "32", "--nap-ms", "250", "--max-docs", "16"].iter().map(|s| s.to_string()).collect() }

    #[test]
    fn the_namespace_is_lsp_and_an_explicit_one_wins() {
        assert_eq!(parse(&base()).unwrap().ns, "lsp");
        let mut a = base(); a.extend(["--ns", "lsp.laptop"].iter().map(|s| s.to_string()));
        assert_eq!(parse(&a).unwrap().ns, "lsp.laptop");
    }

    #[test]
    fn the_numbers_have_no_default_and_no_option_names_a_server() {
        let mut a = base(); a.retain(|x| x != "--max-docs" && x != "16");
        assert!(parse(&a).is_err(), "the watch limit is the owner's number");
        let mut b = base(); b.extend(["--server", "py=x"].iter().map(|s| s.to_string()));
        assert!(parse(&b).unwrap_err().contains("unknown option"), "the seat connects servers, the command line does not");
        assert_eq!(parse(&base()).unwrap().max_docs, 16);
    }
}
