//! `graphlink-os serve <options>`: the program the seat starts from its `peers` fact. It attaches the regions the seat made and maps the host's OS into the peer's
//! cells until the seat's end of the rings is gone (or the process that started it is).
use graphlink_os::cli::parse;
use graphlink_os::serve;
use std::process::exit;

fn fail(why: &str) -> ! { eprintln!("graphlink-os: {why}"); exit(1) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => { let cfg = parse(&args[1..]).unwrap_or_else(|e| fail(&e)); if let Err(e) = serve::run(&cfg) { fail(&e); } }
        _ => fail("usage: graphlink-os serve --peer <name> [--ns <namespace>] --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> [--max-procs <n>] [--max-jobs <n>] [--run-timeout-s <s>] [--keep-finished-s <s>] [--out-cap <bytes>] [--token-file <path>] [--die-with-parent]"),
    }
}
