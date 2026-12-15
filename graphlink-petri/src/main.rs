//! `graphlink-petri serve <options>`: the program the seat starts from its `peers` fact. It attaches the regions the seat made, takes the chat's messages into a petri dish, and says what
//! the dish made of them as cells, until the seat's end of the rings is gone (or the process that started it is).
use graphlink_petri::bridge::Bridge;
use graphlink_petri::cli::parse;
use graphlink_petri::peer::Peer;
use std::process::exit;
use std::time::Duration;

fn fail(why: &str) -> ! { eprintln!("graphlink-petri: {why}"); exit(1) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("serve") { fail("usage: graphlink-petri serve --peer <name> --ns <namespace> --seed <n> --recall-lines <n> --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> [--token-file <path>] [--die-with-parent]"); }
    let cfg = parse(&args[1..]).unwrap_or_else(|e| fail(&e));
    let parent = if cfg.die_with_parent { std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id) } else { 0 };
    let mut peer = Peer::attach_with(&cfg.peer, &cfg.ns, &cfg.numbers, cfg.v2).unwrap_or_else(|e| fail(&format!("cannot attach the seat's regions: {e}")));
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("cannot read the token file {path}: {e}")));
        peer = peer.with_token(token.trim().to_string());
    }
    let mut bridge = Bridge::new(peer, &cfg.ns, cfg.seed, cfg.recall_lines);
    eprintln!("graphlink-petri: serving {} as {}", cfg.peer, cfg.ns);
    loop {
        if let Err(e) = bridge.tick() { fail(&e); }
        if bridge.peer.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) { exit(0); }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    }
}
