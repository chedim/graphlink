//! Where the audio comes from (docs/voice-peer.md, "Where the audio comes from"): the microphone through `arecord`, or a WAV file in its place. Both give 16 kHz mono samples.
use std::io::Read as _;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// What a read of a source gives.
pub enum Read { Samples(Vec<i16>), Nothing, Ended }

/// A 16 kHz mono 16-bit WAV followed by 2 seconds of silence (so that the last utterance ends), read in blocks as fast as the caller asks.
pub struct Feed { samples: Vec<i16>, pos: usize }

/// The most a feed gives at a read: 64 windows (2 seconds), so the link is served between the reads.
const FEED_BLOCK: usize = 64 * crate::segment::WINDOW;

impl Feed {
    pub fn open(path: &str) -> Result<Feed, String> {
        let mut r = hound::WavReader::open(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let s = r.spec();
        if s.channels != 1 || s.sample_rate != 16000 || s.bits_per_sample != 16 || s.sample_format != hound::SampleFormat::Int {
            return Err(format!("{path}: the feed is a 16 kHz mono 16-bit WAV (this one is {} Hz, {} channels, {} bits)", s.sample_rate, s.channels, s.bits_per_sample));
        }
        let mut samples = r.samples::<i16>().collect::<Result<Vec<i16>, _>>().map_err(|e| format!("{path}: {e}"))?;
        samples.extend(std::iter::repeat(0).take(2 * 16000));
        Ok(Feed { samples, pos: 0 })
    }
    pub fn read(&mut self) -> Read {
        if self.pos >= self.samples.len() { return Read::Ended; }
        let end = (self.pos + FEED_BLOCK).min(self.samples.len());
        let out = self.samples[self.pos..end].to_vec();
        self.pos = end;
        Read::Samples(out)
    }
}

/// The microphone: an `arecord` process whose output a thread reads. Dropping it closes the device (the hard mute).
pub struct Live { child: Child, rx: Receiver<Vec<i16>> }

impl Live {
    pub fn open(device: &str) -> Result<Live, String> {
        let mut child = Command::new("arecord").args(["-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1", "-D", device])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cannot start arecord: {e}"))?;
        let mut out = child.stdout.take().ok_or("arecord has no output")?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut block = vec![0u8; 2 * crate::segment::WINDOW];
            while out.read_exact(&mut block).is_ok() {
                let xs: Vec<i16> = block.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                if tx.send(xs).is_err() { return; }
            }
        });
        Ok(Live { child, rx })
    }

    /// What arrived since the last read; `Ended` when `arecord` is gone (the device could not be opened, or went away): `why` says why.
    pub fn read(&mut self) -> Read {
        let mut out: Vec<i16> = vec![];
        loop {
            match self.rx.try_recv() {
                Ok(b) => out.extend(b),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return if out.is_empty() { Read::Ended } else { Read::Samples(out) },
            }
        }
        if out.is_empty() { Read::Nothing } else { Read::Samples(out) }
    }

    /// What `arecord` said when it ended.
    pub fn why(&mut self) -> String {
        let _ = self.child.wait();
        let mut e = String::new();
        if let Some(mut s) = self.child.stderr.take() { let _ = s.read_to_string(&mut e); }
        let e = e.trim();
        if e.is_empty() { "arecord ended".into() } else { e.to_string() }
    }
}

impl Drop for Live { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }
