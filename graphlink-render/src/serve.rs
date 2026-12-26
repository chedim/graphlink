//! The loop of graphlink-render: attach the regions the seat made, then turn until the seat's end of the rings is gone (or the process that started it is).
use crate::bridge::Bridge;
use crate::cli::Serve;
use crate::peer::Peer;
use std::time::Duration;

pub fn run(cfg: &Serve) -> Result<(), String> {
    let parent = if cfg.die_with_parent { std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id) } else { 0 };
    let mut peer = Peer::attach(&cfg.peer, &cfg.ns, concat!("graphlink-render ", env!("CARGO_PKG_VERSION")), cfg.v2).map_err(|e| format!("cannot attach the seat's rings: {e}"))?;
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).map_err(|e| format!("cannot read the token file {path}: {e}"))?;
        peer = peer.with_token(token.trim().to_string());   // never printed
    }
    let mut bridge = Bridge::new(peer, &cfg.ns);
    #[cfg(feature = "window")]
    { bridge = bridge.with_presenter(Box::new(crate::window::Native::default())); }
    eprintln!("graphlink-render: serving {} as {}", cfg.peer, cfg.ns);
    loop {
        bridge.tick()?;
        if bridge.peer.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) {
            // the seat is gone: nothing is in flight (a write is answered in the turn it arrives); the scene and the frames are memory, freed with the process
            eprintln!("graphlink-render: the seat's end of the rings is gone; goodbye");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    }
}
