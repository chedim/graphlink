//! The loop of graphlink-speech: attach the regions the seat made, speak what it creates. The engines are made on a thread of their own, so the link and the deletes are served while one works.
use crate::aplay::Aplay;
use crate::bridge::{Config, Speech};
use crate::cli::Serve;
use crate::engine::Threaded;
use crate::peer::Peer;
use crate::synth::Synth;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

pub fn run(cfg: &Serve, synth: Box<dyn Synth + Send>) -> Result<(), String> {
    let parent = if cfg.die_with_parent { std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id) } else { 0 };
    let mut owner = Peer::attach(&cfg.peer, &cfg.ns, concat!("graphlink-speech ", env!("CARGO_PKG_VERSION")), cfg.v2).map_err(|e| format!("cannot attach the seat's rings: {e}"))?;
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).map_err(|e| format!("cannot read the token file {path}: {e}"))?;
        owner = owner.with_token(token.trim().to_string());   // never printed
    }
    let dir = std::env::temp_dir().join(format!("graphlink-speech-{}", std::process::id()));
    let player = Aplay::new(&cfg.aplay, &cfg.device, dir.clone())?;
    let mut speech = Speech::with_engine(Box::new(owner), Box::new(Threaded::new(synth)), Box::new(player), Config { ns: cfg.ns.clone(), keep: cfg.keep, max_chars: cfg.max_chars });
    eprintln!("graphlink-speech: serving {} ({})", cfg.ns, cfg.device);
    let end = loop {
        if let Err(e) = speech.tick(now()) { break Err(e); }
        if speech.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) { break Ok(()); }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    };
    let _ = std::fs::remove_dir_all(&dir);
    end
}
