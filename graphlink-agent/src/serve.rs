//! The loop of graphlink-agent: attach the regions the seat made, then turn until the seat's end of the rings is gone (or the process that started it is).
use crate::bridge::Bridge;
use crate::cli::Serve;
use crate::peer::Peer;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn now_s() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

pub fn run(cfg: &Serve) -> Result<(), String> {
    let parent = if cfg.die_with_parent { std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id) } else { 0 };
    let mut peer = Peer::attach_with(&cfg.peer, &cfg.ns, &cfg.numbers, None).map_err(|e| format!("cannot attach the seat's regions: {e}"))?;
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).map_err(|e| format!("cannot read the token file {path}: {e}"))?;
        peer = peer.with_token(token.trim().to_string());   // never printed
    }
    let mut bridge = Bridge::new(peer, &cfg.ns, cfg.bins.clone());
    eprintln!("graphlink-agent: serving {} as {}", cfg.peer, cfg.ns);
    loop {
        bridge.tick(now_s())?;
        if bridge.peer.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    }
}
