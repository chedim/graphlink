//! `graphlink-react serve <options>`: the program the seat starts from its `peers` fact. It attaches the regions the seat made and answers the seat's requests with calls to the
//! server, until the seat's end of the rings is gone (or the process that started it is).
use graphlink_react::cli::parse;
use graphlink_react::handler::{Config, Handler};
use graphlink_react::peer::Peer;
use std::process::exit;
use std::time::Duration;

fn fail(why: &str) -> ! { eprintln!("graphlink-react: {why}"); exit(1) }

fn serve(args: &[String]) -> ! {
    let cfg = parse(args).unwrap_or_else(|e| fail(&e));
    // the key is the environment's, checked here so that a seat that cannot answer says so at the start and not at the first turn; its value is never printed
    if let Some(name) = &cfg.key_env {
        if std::env::var(name).map(|k| k.is_empty()).unwrap_or(true) { fail(&format!("the environment variable {name}, which holds the API key, is not set in the environment of this process")); }
    }
    let parent = if cfg.die_with_parent {
        std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id)
    } else { 0 };
    let mut peer = Peer::attach_with(&cfg.peer, &cfg.ns, &cfg.numbers, cfg.v2).unwrap_or_else(|e| fail(&format!("cannot attach the seat's regions: {e}")));
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("cannot read the token file {path}: {e}")));
        peer = peer.with_token(token.trim().to_string());   // never printed
    }
    let door_token = cfg.door_token_file.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| t.trim().to_string());
    let mut handler = Handler::new(Config { ns: cfg.ns.clone(), curl_bin: cfg.curl_bin.clone(), base_url: cfg.base_url.clone(), model: cfg.model.clone(), key_env: cfg.key_env.clone(), door_url: cfg.door_url.clone(), door_token, term_wait: Duration::from_millis(cfg.term_wait_ms), reasoning: cfg.reasoning.clone(), connector_ns: cfg.connector_ns.clone() });
    eprintln!("graphlink-react: serving {} as {} (model {} at {})", cfg.peer, cfg.ns, cfg.model, cfg.base_url);
    loop {
        if let Err(e) = handler.tick(&mut peer) { handler.shutdown(); fail(&e); }
        if peer.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) { handler.shutdown(); exit(0); }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        _ => fail("usage: graphlink-react serve --peer <name> --ns <namespace> --os-ns <the OS peer's namespace> --curl-bin <path> --base-url <url> --model <name> [--key-env <VAR>] --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> --term-wait-ms <n> [--token-file <path>] [--die-with-parent]"),
    }
}
