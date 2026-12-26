//! The loop of graphlink-voice: attach the regions the seat made, and while unmuted read the audio, cut utterances, hand them to the speech to text thread and show what comes back.
use crate::audio::{Feed, Live, Read};
use crate::bridge::Bridge;
use crate::cli::Serve;
use crate::peer::Peer;
use crate::segment::{Segmenter, WINDOW};
use crate::{stt, vad::Vad};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a device that could not be opened waits before the next try.
const RETRY: Duration = Duration::from_secs(5);

fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

pub fn run(cfg: &Serve) -> Result<(), String> {
    let parent = if cfg.die_with_parent { std::env::var("GRAPHLINK_PARENT").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or_else(std::os::unix::process::parent_id) } else { 0 };
    crate::cli::check_models(&cfg.vad_model, &cfg.stt_model, cfg.spk_model.as_deref())?;
    let mut vad = Vad::load(&cfg.vad_model)?;
    let worker = stt::spawn(&cfg.stt_model, cfg.stt_threads, cfg.spk_model.clone().map(|m| (m, cfg.spk_min_ms)))?;
    let mut peer = Peer::attach(&cfg.peer, &cfg.ns, concat!("graphlink-voice ", env!("CARGO_PKG_VERSION")), cfg.v2).map_err(|e| format!("cannot attach the seat's rings: {e}"))?;
    if let Some(path) = &cfg.token_file {
        let token = std::fs::read_to_string(path).map_err(|e| format!("cannot read the token file {path}: {e}"))?;
        peer = peer.with_token(token.trim().to_string());   // never printed
    }
    let mut bridge = Bridge::new(peer, &cfg.ns, cfg.keep);
    let mut seg = Segmenter::new(cfg.params);
    let mut feed = cfg.feed.as_deref().map(Feed::open).transpose()?;
    let mut live: Option<Live> = None;
    let mut retry_at = Instant::now();
    let (mut was_muted, mut epoch) = (true, 0u64);
    let mut pending: Vec<f32> = vec![];
    eprintln!("graphlink-voice: serving {} ({}), muted", cfg.ns, cfg.feed.as_deref().unwrap_or(&cfg.device));
    loop {
        bridge.tick()?;
        if bridge.muted() != was_muted {
            was_muted = bridge.muted();
            epoch += 1;   // what is being read when the mic is muted or unmuted is dropped, and so is a transcript still coming
            seg.reset(); vad.reset(); pending.clear();
            if was_muted { live = None; }   // the device is closed
        }
        if !was_muted {
            let got = match (&mut feed, &mut live) {
                (Some(f), _) => f.read(),
                (None, Some(l)) => l.read(),
                (None, None) if Instant::now() >= retry_at => match Live::open(&cfg.device) { Ok(l) => { live = Some(l); Read::Nothing } Err(e) => { bridge.set_error(Some(e)); retry_at = Instant::now() + RETRY; Read::Nothing } },
                (None, None) => Read::Nothing,
            };
            match got {
                Read::Samples(xs) => {
                    bridge.set_error(None);
                    pending.extend(xs.iter().map(|x| *x as f32 / 32768.0));
                    while pending.len() >= WINDOW {
                        let w: Vec<f32> = pending.drain(..WINDOW).collect();
                        let p = vad.prob(&w)?;
                        if let Some(u) = seg.push(&w, p) { let _ = worker.tx.send(stt::Job { samples: u.samples, duration_ms: u.duration_ms, at: now(), epoch }); }
                    }
                }
                Read::Ended if live.is_some() => {
                    let why = live.as_mut().map(|l| l.why()).unwrap_or_default();
                    live = None; seg.reset(); vad.reset(); pending.clear();
                    bridge.set_error(Some(why)); retry_at = Instant::now() + RETRY;
                }
                Read::Ended | Read::Nothing => {}
            }
        }
        while let Ok(d) = worker.rx.try_recv() {
            if d.epoch == epoch && !was_muted && !stt::is_mark(&d.text) { bridge.add_utterance(&d.text, d.at, d.duration_ms, d.confidence, d.level, &d.lang, &d.vec); }
        }
        if bridge.is_closed() || (parent != 0 && std::os::unix::process::parent_id() != parent) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(cfg.nap_ms));
    }
}
