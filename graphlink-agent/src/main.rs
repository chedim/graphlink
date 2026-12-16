//! `graphlink-agent serve <options>`: the program the seat starts from its `peers` fact.
use graphlink_agent::cli::parse;
use graphlink_agent::serve;

fn fail(why: &str) -> ! { eprintln!("graphlink-agent: {why}"); std::process::exit(1) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => { let cfg = parse(&args[1..]).unwrap_or_else(|e| fail(&e)); if let Err(e) = serve::run(&cfg) { fail(&e); } }
        _ => fail("usage: graphlink-agent serve --peer <name> [--ns <namespace>] --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> [--claude <path>] [--opencode <path>] [--token-file <path>] [--die-with-parent]"),
    }
}
