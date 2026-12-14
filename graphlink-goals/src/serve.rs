//! `graphlink-goals serve`: attach the regions the seat made, load the durable goal rows, run the planner/worker turns
//! when a model is named, and answer the writes the seat forwards to `<ns>::...` until the seat's end of the rings is gone.
use crate::bridge::Bridge;
use crate::cli::Serve;
use crate::model::{Provider, ToolBroker};
use crate::peer::Peer;
use crate::state::State;
use crate::turns::Runner;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub fn run(cfg: &Serve) -> Result<(), String> {
    let token = match &cfg.token_file {
        Some(p) => Some(std::fs::read_to_string(p).map_err(|e| format!("{p}: cannot read the peer token: {e}"))?.trim().to_string()),
        None => None,
    };
    let mut peer = Peer::attach_with(&cfg.peer, &cfg.ns, &cfg.numbers, cfg.v2)?;
    if let Some(t) = token { peer = peer.with_token(t); }
    let state = Arc::new(Mutex::new(State::open(&cfg.store)?));
    let broker = Arc::new(ToolBroker::new());
    eprintln!("graphlink-goals: serving {} as {} (store {})", cfg.peer, cfg.ns, cfg.store);
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(r) = runner(cfg, broker.clone())? { r.spawn(state.clone(), stop.clone()); }
    let mut bridge = Bridge::new(peer, state, broker);
    let nap = Duration::from_millis(cfg.nap_ms);
    loop {
        if bridge.peer().is_closed() { stop.store(true, Ordering::Relaxed); return Ok(()); }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        bridge.tick(now)?;
        std::thread::sleep(nap);
    }
}

fn runner(cfg: &Serve, broker: Arc<ToolBroker>) -> Result<Option<Runner>, String> {
    // a connector peer answers every call: no server, no key, no model of ours
    if let Some(ns) = &cfg.connector_ns {
        eprintln!("graphlink-goals: model calls go to the connector peer {ns} over the link (pool {}, {} rounds; tools over GraphLink)", cfg.pool, cfg.max_rounds);
        return Ok(Some(Runner { provider: Provider { curl_bin: cfg.curl_bin.clone(), base_url: String::new(), model: "connector".into(), key: None, reasoning: None, connector: Some((ns.clone(), broker.clone())) }, broker: Some(broker), pool: cfg.pool, max_rounds: cfg.max_rounds }));
    }
    let (Some(base_url), Some(model)) = (&cfg.base_url, &cfg.model) else {
        if cfg.base_url.is_some() || cfg.model.is_some() { eprintln!("graphlink-goals: --base-url and --model must be given together; turns are off"); }
        return Ok(None);
    };
    let key = match &cfg.key_env {
        Some(env) => Some(std::env::var(env).map_err(|_| format!("{env} is not set (named by --key-env)"))?),
        None => None,
    };
    eprintln!("graphlink-goals: model {model} at {base_url} (pool {}, {} rounds; tools over GraphLink)", cfg.pool, cfg.max_rounds);
    Ok(Some(Runner { provider: Provider { curl_bin: cfg.curl_bin.clone(), base_url: base_url.clone(), model: model.clone(), key, reasoning: None, connector: None }, broker: Some(broker), pool: cfg.pool, max_rounds: cfg.max_rounds }))
}
