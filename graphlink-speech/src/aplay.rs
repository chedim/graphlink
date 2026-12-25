//! The real speaker (docs/speech-peer.md, "The speaker"): a wav file in the peer's own directory and `aplay -q -D <device> <file>`, one at a time.
use crate::play::Player;
use crate::synth::Audio;
use crate::wav;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

pub struct Aplay { program: String, device: String, dir: PathBuf, n: u64, child: Option<Child>, file: Option<PathBuf>, failed: Option<String> }

impl Aplay {
    pub fn new(program: &str, device: &str, dir: PathBuf) -> Result<Aplay, String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        Ok(Aplay { program: program.to_string(), device: device.to_string(), dir, n: 0, child: None, file: None, failed: None })
    }

    fn clean(&mut self) { if let Some(f) = self.file.take() { let _ = std::fs::remove_file(f); } }
}

impl Player for Aplay {
    fn play(&mut self, audio: &Audio, _now: f64) -> Result<(), String> {
        self.stop();
        self.n += 1;
        let file = self.dir.join(format!("say-{}.wav", self.n));
        std::fs::write(&file, wav::encode(&audio.samples, audio.rate)).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        match Command::new(&self.program).args(["-q", "-D", &self.device]).arg(&file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
            Ok(c) => { self.child = Some(c); self.file = Some(file); self.failed = None; Ok(()) }
            Err(e) => { let _ = std::fs::remove_file(&file); Err(format!("cannot run {}: {e}", self.program)) }
        }
    }

    fn finished(&mut self, _now: f64) -> bool {
        let Some(c) = self.child.as_mut() else { return true };
        match c.try_wait() {
            Ok(None) => false,
            Ok(Some(status)) => {
                let mut said = String::new();
                if let Some(mut e) = c.stderr.take() { let _ = e.read_to_string(&mut said); }
                if !status.success() { self.failed = Some(format!("{} on {} failed ({status}): {}", self.program, self.device, said.trim())); }
                self.child = None;
                self.clean();
                true
            }
            Err(e) => { self.failed = Some(format!("{}: {e}", self.program)); self.child = None; self.clean(); true }
        }
    }

    fn failure(&mut self) -> Option<String> { self.failed.take() }

    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() { let _ = c.kill(); let _ = c.wait(); }
        self.clean();
    }
}
