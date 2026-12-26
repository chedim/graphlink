//! The loop of graphlink-os: attach the regions the seat made, then turn until the seat's end of the rings is gone (or the process that started it is). One turn
//! is: take the seat's frames, run the Process verbs it wrote, reap/check the processes, and once open observe the host and publish what changed (the peer skips
//! what did not).
use crate::bridge::Bridge;
use crate::cli::Serve;
use crate::os;
use crate::peer::Peer;
use crate::proc::Jobs;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The wall clock in seconds (the `observed_at` every reading carries): the peer's own clock, not the seat's round time.
pub fn now_s() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

pub fn run(cfg: &Serve) -> Result<(), String> {
    let parent = if cfg.die_with_parent {
        std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id)
    } else { 0 };
    let mut peer = Peer::attach(&cfg.peer, &cfg.ns, concat!("graphlink-os ", env!("CARGO_PKG_VERSION")), cfg.v2).map_err(|e| format!("cannot attach the seat's rings: {e}"))?;
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).map_err(|e| format!("cannot read the token file {path}: {e}"))?;
        peer = peer.with_token(token.trim().to_string());   // never printed
    }
    let mut jobs = Jobs::new();
    if let Some(n) = cfg.max_jobs { jobs = jobs.max_jobs(n); }
    if let Some(n) = cfg.out_cap { jobs = jobs.out_cap(n); }
    if let Some(s) = cfg.run_timeout_s { jobs = jobs.run_timeout_s(s); }
    if let Some(s) = cfg.keep_finished_s { jobs = jobs.keep_finished_s(s); }
    let mut bridge = Bridge::new(peer, &cfg.ns, os::sources(cfg.max_procs.unwrap_or(usize::MAX)), jobs);
    eprintln!("graphlink-os: serving {} as {} (host {})", cfg.peer, cfg.ns, os::hostname());
    loop {
        bridge.tick(now_s())?;
        if bridge.peer.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    }
}
