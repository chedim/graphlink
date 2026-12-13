//! `graphlink-goals serve`: attach the regions the seat made, load the durable goal rows, run the planner/worker turns
//! when a model is named, and answer the writes the seat forwards to `<ns>::...` until the seat's end of the rings is gone.
use crate::bridge::Bridge;
use crate::cli::Serve;
use crate::model::{Door, Provider};
use crate::peer::Peer;
use crate::state::State;
use crate::turns::Runner;
use std::time::Duration;

pub fn run(cfg: &Serve) -> Result<(), String> {
    let token = match &cfg.token_file {
        Some(p) => Some(std::fs::read_to_string(p).map_err(|e| format!("{p}: cannot read the peer token: {e}"))?.trim().to_string()),
        None => None,
    };
    let mut peer = Peer::attach_with(&cfg.peer, &cfg.ns, &cfg.numbers, cfg.v2)?;
    if let Some(t) = token { peer = peer.with_token(t); }
    let state = State::open(&cfg.store)?;
    eprintln!("graphlink-goals: serving {} as {} (store {})", cfg.peer, cfg.ns, cfg.store);
    let runner = runner(cfg)?;
    let mut bridge = Bridge::new(peer, state);
    let nap = Duration::from_millis(cfg.nap_ms);
    loop {
        if bridge.peer().is_closed() { return Ok(()); }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        bridge.tick(now)?;
        if let Some(r) = &runner { r.step(bridge.state_mut(), now)?; }
        std::thread::sleep(nap);
    }
}

fn runner(cfg: &Serve) -> Result<Option<Runner>, String> {
    let (Some(base_url), Some(model)) = (&cfg.base_url, &cfg.model) else {
        if cfg.base_url.is_some() || cfg.model.is_some() { eprintln!("graphlink-goals: --base-url and --model must be given together; turns are off"); }
        return Ok(None);
    };
    let key = match &cfg.key_env {
        Some(env) => Some(std::env::var(env).map_err(|_| format!("{env} is not set (named by --key-env)"))?),
        None => None,
    };
    let door = match &cfg.door_url {
        Some(url) => {
            let token = match &cfg.door_token_file {
                Some(p) => Some(std::fs::read_to_string(p).map_err(|e| format!("{p}: cannot read the door token: {e}"))?.trim().to_string()),
                None => None,
            };
            Some(Door { curl_bin: cfg.curl_bin.clone(), url: url.clone(), token })
        }
        None => None,
    };
    eprintln!("graphlink-goals: model {model} at {base_url}{} (pool {}, {} rounds)", if door.is_some() { ", door tools on" } else { ", no door: workers stay owed" }, cfg.pool, cfg.max_rounds);
    Ok(Some(Runner { provider: Provider { curl_bin: cfg.curl_bin.clone(), base_url: base_url.clone(), model: model.clone(), key, reasoning: None }, door, pool: cfg.pool, max_rounds: cfg.max_rounds }))
}
