//! `graphlink-lsp serve <options>`: the program the seat starts from its `peers` fact (docs/lsp.md).
use graphlink_lsp::cli::parse;
use graphlink_lsp::serve;
use std::process::exit;

fn fail(why: &str) -> ! { eprintln!("graphlink-lsp: {why}"); exit(1) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => { let cfg = parse(&args[1..]).unwrap_or_else(|e| fail(&e)); if let Err(e) = serve::run(&cfg) { fail(&e); } }
        _ => fail("usage: graphlink-lsp serve --peer <name> [--ns <namespace>] --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n> --nap-ms <n> --max-docs <n> [--root <dir>] [--token-file <path>] [--die-with-parent]"),
    }
}
