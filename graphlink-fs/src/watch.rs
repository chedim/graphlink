//! The disk, watched: the host's native file watcher (the `notify` crate: FSEvents, inotify, kqueue) tells the peer what changed, so that nothing is read on a timer.
//! A path is watched through its nearest existing folder while it does not exist yet; an event makes the want be tried again. A watcher that cannot start or cannot watch is an error that is said (never a silent fall back to polling).
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

pub struct Watch {
    watcher: Result<RecommendedWatcher, String>,
    rx: Receiver<PathBuf>,
    /// what is wanted: the path -> recursive
    wants: HashMap<PathBuf, bool>,
    /// what is watched for it: the path -> the folder that is (the nearest one that exists) and the error, if there is one
    have: HashMap<PathBuf, (PathBuf, String)>,
}

impl Watch {
    pub fn new() -> Watch {
        let (tx, rx) = channel();
        let watcher = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            let Ok(ev) = ev else { return };
            // a read of the disk (git reads it too) is no change; git's loose objects are written and never changed
            if matches!(ev.kind, EventKind::Access(_)) { return; }
            for p in ev.paths {
                let comps: Vec<_> = p.components().collect();
                if comps.windows(2).any(|w| w[0].as_os_str() == ".git" && w[1].as_os_str() == "objects") { continue; }
                let _ = tx.send(p);
            }
        }).map_err(|e| format!("cannot start the file watcher: {e}"));
        Watch { watcher, rx, wants: HashMap::new(), have: HashMap::new() }
    }

    /// Wants `path` watched (a folder, `recursive` or not). The error is why it is not watched, if it cannot be.
    pub fn ensure(&mut self, path: &Path, recursive: bool) -> Result<(), String> {
        if self.wants.get(path) != Some(&recursive) { self.wants.insert(path.to_path_buf(), recursive); self.have.remove(path); }
        match self.have.get(path) { Some((_, e)) if !e.is_empty() => Err(e.clone()), Some(_) => Ok(()), None => self.try_watch(path) }
    }

    fn try_watch(&mut self, path: &Path) -> Result<(), String> {
        let recursive = self.wants.get(path).copied().unwrap_or(false);
        let watcher = match &mut self.watcher { Ok(w) => w, Err(e) => { let e = e.clone(); self.have.insert(path.to_path_buf(), (path.to_path_buf(), e.clone())); return Err(e); } };
        let mut at = path.to_path_buf();
        while !at.exists() { match at.parent() { Some(p) => at = p.to_path_buf(), None => break } }
        let mode = if recursive && at == path { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive };
        let res = watcher.watch(&at, mode).map_err(|e| format!("cannot watch {}: {e}", at.display()));
        self.have.insert(path.to_path_buf(), (at, res.clone().err().unwrap_or_default()));
        res
    }

    /// The paths that changed since the last call. A want whose folder did not exist is tried again when anything changed.
    pub fn drain(&mut self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = vec![];
        while let Ok(p) = self.rx.try_recv() { out.push(p); }
        if !out.is_empty() {
            let waiting: Vec<PathBuf> = self.have.iter().filter(|(p, (at, e))| at != *p && e.is_empty() && p.exists()).map(|(p, _)| p.clone()).collect();
            for p in waiting { self.have.remove(&p); let _ = self.try_watch(&p); }
        }
        out
    }
}
