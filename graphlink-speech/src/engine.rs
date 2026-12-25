//! How the peer asks an engine for speech (docs/speech-peer.md, "The engines"): `start` one job, `ready` gives its speech when it is made. `Inline` makes it in the turn (the tests with a fake engine); `Threaded` makes it on a thread
//! of its own, so the link and the deletes are served while an engine works; `Router` is one engine out of the voices of several.
use crate::synth::{Audio, Synth};
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};

pub trait Engine {
    fn voices(&self) -> Vec<String>;
    /// Asks for the speech of a job; the jobs are made in the order they were asked.
    fn start(&mut self, job: u64, text: &str, voice: &str, rate: Option<f64>, pitch: Option<f64>);
    /// The speech of a job that is made, or why not; `None` while nothing is ready.
    fn ready(&mut self) -> Option<(u64, Result<Audio, String>)>;
}

pub struct Inline { synth: Box<dyn Synth>, made: VecDeque<(u64, Result<Audio, String>)> }
impl Inline { pub fn new(synth: Box<dyn Synth>) -> Inline { Inline { synth, made: VecDeque::new() } } }
impl Engine for Inline {
    fn voices(&self) -> Vec<String> { self.synth.voices() }
    fn start(&mut self, job: u64, text: &str, voice: &str, rate: Option<f64>, pitch: Option<f64>) { let r = self.synth.synth(text, voice, rate, pitch); self.made.push_back((job, r)); }
    fn ready(&mut self) -> Option<(u64, Result<Audio, String>)> { self.made.pop_front() }
}

type Job = (u64, String, String, Option<f64>, Option<f64>);

pub struct Threaded { voices: Vec<String>, tx: Sender<Job>, rx: Receiver<(u64, Result<Audio, String>)> }
impl Threaded {
    pub fn new(mut synth: Box<dyn Synth + Send>) -> Threaded {
        let voices = synth.voices();
        let (tx, jobs) = channel::<Job>();
        let (done, rx) = channel();
        std::thread::spawn(move || {
            while let Ok((job, text, voice, rate, pitch)) = jobs.recv() {
                if done.send((job, synth.synth(&text, &voice, rate, pitch))).is_err() { return; }
            }
        });
        Threaded { voices, tx, rx }
    }
}
impl Engine for Threaded {
    fn voices(&self) -> Vec<String> { self.voices.clone() }
    fn start(&mut self, job: u64, text: &str, voice: &str, rate: Option<f64>, pitch: Option<f64>) { let _ = self.tx.send((job, text.to_string(), voice.to_string(), rate, pitch)); }
    fn ready(&mut self) -> Option<(u64, Result<Audio, String>)> { self.rx.try_recv().ok() }
}

/// The engines of the peer as one: a voice is made by the engine that lists it.
pub struct Router { pub parts: Vec<Box<dyn Synth + Send>> }
impl Synth for Router {
    fn voices(&self) -> Vec<String> { self.parts.iter().flat_map(|p| p.voices()).collect() }
    fn synth(&mut self, text: &str, voice: &str, rate: Option<f64>, pitch: Option<f64>) -> Result<Audio, String> {
        match self.parts.iter_mut().find(|p| p.voices().iter().any(|v| v == voice)) { Some(p) => p.synth(text, voice, rate, pitch), None => Err(format!("no voice {voice}")) }
    }
}
