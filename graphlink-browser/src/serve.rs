//! The loop of graphlink-browser: attach the regions the seat made, then turn until the seat's end of the rings is gone (or the process that started it is).
use crate::bridge::Bridge;
use crate::cli::Serve;
use crate::peer::Peer;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static TERMINATED: AtomicBool = AtomicBool::new(false);
extern "C" fn on_term(_: libc::c_int) { TERMINATED.store(true, Ordering::SeqCst); }

/// SIGTERM and SIGINT only ask the loop to end (it closes the browser on its way out); true once one came.
pub fn term_requested() -> bool {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| unsafe { libc::signal(libc::SIGTERM, on_term as usize); libc::signal(libc::SIGINT, on_term as usize); });
    TERMINATED.load(Ordering::SeqCst)
}

pub fn run(cfg: &Serve) -> Result<(), String> {
    let parent = if cfg.die_with_parent { std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id) } else { 0 };
    let mut peer = Peer::attach(&cfg.peer, &cfg.ns, concat!("graphlink-browser ", env!("CARGO_PKG_VERSION")), cfg.v2).map_err(|e| format!("cannot attach the seat's rings: {e}"))?;
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).map_err(|e| format!("cannot read the token file {path}: {e}"))?;
        peer = peer.with_token(token.trim().to_string());   // never printed
    }
    let mut bridge = Bridge::new(peer, &cfg.ns, cfg.chrome.clone());
    eprintln!("graphlink-browser: serving {} as {}", cfg.peer, cfg.ns);
    loop {
        bridge.tick(0.0)?;
        if bridge.peer.is_closed() || term_requested() || (parent != 0 && std::os::unix::process::parent_id() != parent) { bridge.shutdown(); return Ok(()); }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    }
}
