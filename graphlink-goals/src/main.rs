//! `graphlink-goals serve <options>`: the durable goals peer the seat starts from its `peers` fact.
use graphlink_goals::cli::parse;
use graphlink_goals::serve;
use std::process::exit;

fn fail(why: &str) -> ! { eprintln!("graphlink-goals: {why}"); exit(1) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => {
            let cfg = parse(&args[1..]).unwrap_or_else(|e| fail(&e));
            if let Err(e) = serve::run(&cfg) { fail(&e); }
        }
        _ => fail("usage: graphlink-goals serve --peer <name> [--ns goals] --store <file> --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> [--token-file <path>] [--die-with-parent] [--curl-bin curl] [--base-url <url> --model <name> [--key-env <var>]] [--door-url <url> [--door-token-file <path>]] [--pool <n>] [--max-rounds <n>] [v2 options]"),
    }
}
