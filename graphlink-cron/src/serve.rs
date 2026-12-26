//! The loop of graphlink-cron: attach the regions the seat made, then turn until the seat's end of the rings is gone (or the process that started it is).
use crate::bridge::Bridge;
use crate::cli::Serve;
use crate::peer::Peer;
use std::time::Duration;

/// the epoch second now: the clock the bridge is given (a test gives its own)
fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

pub fn run(cfg: &Serve) -> Result<(), String> {
    let parent = if cfg.die_with_parent { std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id) } else { 0 };
    let mut peer = Peer::attach(&cfg.peer, &cfg.ns, concat!("graphlink-cron ", env!("CARGO_PKG_VERSION")), cfg.v2).map_err(|e| format!("cannot attach the seat's rings: {e}"))?;
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).map_err(|e| format!("cannot read the token file {path}: {e}"))?;
        peer = peer.with_token(token.trim().to_string());   // never printed
    }
    let mut bridge = Bridge::new(peer, &cfg.ns);
    eprintln!("graphlink-cron: serving {} as {}", cfg.peer, cfg.ns);
    loop {
        bridge.tick(now())?;
        if bridge.peer.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    }
}
