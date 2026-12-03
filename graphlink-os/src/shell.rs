//! THE SHELL (#1143): ONE long-lived `bash` the OS peer owns, line-based. The seat drives it by writing `os.<host>::Shell:main.cmd = '<a line>'`, forwarded over the link; the peer writes
//! the line to the shell's input, collects what it said, and publishes it as cells (`os.<host>::Shell:main.out`, `.err`, `.rc`, `.seq`). The process keeps its OWN state (cwd, variables),
//! so consecutive lines see each other's work -- an open shell, not one process per command. The output is the peer's to publish; the seat only asks.
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

/// A persistent shell: its state lives in the process (a `cd` or an `export` stays for the next line).
pub struct Shell {
    stdin: Mutex<Option<ChildStdin>>,
    out: Arc<Mutex<Vec<u8>>>,
    err: Arc<Mutex<Vec<u8>>>,
    child: Mutex<Child>,
}

impl Shell {
    /// Start the program ONCE (`cmd`, a shell line): its stdin, stdout and stderr are piped, and two reader threads collect what it says.
    pub fn open(cmd: &str) -> Result<Shell, String> {
        let mut c = Command::new("sh");
        c.arg("-c").arg(cmd).arg("sh").current_dir(std::env::current_dir().unwrap_or_else(|_| "/".into())).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let mut child = c.spawn().map_err(|e| format!("cannot start the shell {cmd:?}: {e}"))?;
        let stdin = child.stdin.take();
        let (out, err) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        if let Some(o) = child.stdout.take() { drain(o, out.clone()); }
        if let Some(e) = child.stderr.take() { drain(e, err.clone()); }
        Ok(Shell { stdin: Mutex::new(stdin), out, err, child: Mutex::new(child) })
    }

    /// Whether the process is still there (it has not exited).
    pub fn alive(&self) -> bool { self.child.lock().unwrap_or_else(|x| x.into_inner()).try_wait().ok().flatten().is_none() }

    /// Run one line: it goes to the shell's input (`text` + a newline). What it says is collected later (the next turns), never here.
    pub fn run(&self, text: &str) -> Result<(), String> {
        let mut g = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_mut() {
            Some(w) => { let mut line = text.to_string(); if !line.ends_with('\n') { line.push('\n'); } w.write_all(line.as_bytes()).and_then(|_| w.flush()).map_err(|e| format!("the shell no longer takes input: {e}")) }
            None => Err("the shell is closed".into()),
        }
    }

    /// What the shell said since the last collect (stdout, stderr) and whether it is still running. The buffers are drained, so each byte is published once.
    pub fn take(&self) -> (String, String, Option<i64>) {
        let o = String::from_utf8_lossy(&std::mem::take(&mut *self.out.lock().unwrap_or_else(|e| e.into_inner()))).into_owned();
        let e = String::from_utf8_lossy(&std::mem::take(&mut *self.err.lock().unwrap_or_else(|e| e.into_inner()))).into_owned();
        let rc = self.child.lock().unwrap_or_else(|x| x.into_inner()).try_wait().ok().flatten().map(|s| s.code().map(|c| c as i64).unwrap_or(-1));
        (o, e, rc)
    }
}

fn drain(mut src: impl Read + Send + 'static, sink: Arc<Mutex<Vec<u8>>>) {
    let _ = std::thread::Builder::new().name("graphlink-os-shell".into()).spawn(move || {
        let mut b = [0u8; 8192];
        loop {
            match src.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(n) => { sink.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&b[..n]); }
            }
        }
    });
}
