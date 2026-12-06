//! THE SHELL (#1143): ONE long-lived `bash` the OS peer owns, line-based. The seat drives it by writing `<ns>::Shell:main.cmd`, forwarded over the link; the peer writes the line to the shell's
//! input and collects what it said. The process keeps its OWN state (cwd, variables), so consecutive lines see each other's work -- an open shell, not one process per command.
//!
//! WHICH OUTPUT IS WHOSE: every line is followed by a marker the shell itself prints on both streams (`<M> <seq> <rc>` on stdout, `<M> <seq>` on stderr, `M` unique to this shell process), so what lies
//! between two markers is that line's output and nothing else. The line runs in a brace group with its input from `/dev/null` (state stays, but a `cat` cannot eat the next line from the pipe),
//! and a line that does not parse (`bash -n`) is answered with the parse error and never reaches the shell (an unclosed quote would swallow the marker and every later line).
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

/// What one line said.
#[derive(Clone, Debug, PartialEq)]
pub struct Said { pub seq: i64, pub out: String, pub err: String, pub rc: i64 }

/// A persistent shell: its state lives in the process (a `cd` or an `export` stays for the next line).
pub struct Shell {
    stdin: Mutex<Option<ChildStdin>>,
    out: Arc<Mutex<Vec<u8>>>,
    err: Arc<Mutex<Vec<u8>>>,
    child: Mutex<Child>,
    /// the marker of this process: unique, so a line's own output cannot forge it
    mark: String,
    /// the halves of lines that are not whole yet: seq -> (stdout and code, stderr)
    half: Mutex<HashMap<i64, (Option<(String, i64)>, Option<String>)>>,
    /// the lines sent and not finished, in the order sent
    sent: Mutex<VecDeque<i64>>,
}

fn nonce() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("__GL{:x}{:x}__", std::process::id(), t)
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
        Ok(Shell { stdin: Mutex::new(stdin), out, err, child: Mutex::new(child), mark: nonce(), half: Mutex::new(HashMap::new()), sent: Mutex::new(VecDeque::new()) })
    }

    /// Whether the process is still there (it has not exited).
    pub fn alive(&self) -> bool { self.child.lock().unwrap_or_else(|x| x.into_inner()).try_wait().ok().flatten().is_none() }

    /// The shell process id: a running line's processes are its children, so signalling them cannot touch the shell itself.
    pub fn pid(&self) -> i32 { self.child.lock().unwrap_or_else(|x| x.into_inner()).id() as i32 }

    /// Whether `text` parses as shell (`bash -n`): `Ok`, or the parser's words.
    pub fn parses(text: &str) -> Result<(), String> {
        let o = Command::new("bash").arg("-n").arg("-c").arg(text).stdin(Stdio::null()).output().map_err(|e| format!("cannot check the line: {e}"))?;
        if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
    }

    /// Run one line as number `seq`: it goes to the shell's input inside a brace group, followed by the markers. What it says is collected by `finished`, never here.
    pub fn run(&self, seq: i64, text: &str) -> Result<(), String> {
        let m = &self.mark;
        // the line's exit code is kept, then `wait` reaps its background jobs BEFORE the marker: a line that backgrounds (`cmd &`) does not end (and cannot orphan a process) until what it started is done -- and the owner's line timeout then applies to it like to any other line
        let script = format!("{{\n{text}\n__gl_rc=$?\nwait\n}} </dev/null\nprintf '\\n%s %s %s\\n' '{m}' {seq} \"$__gl_rc\"; printf '\\n%s %s\\n' '{m}' {seq} >&2; unset __gl_rc\n");
        let mut g = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_mut() {
            Some(w) => {
                w.write_all(script.as_bytes()).and_then(|_| w.flush()).map_err(|e| format!("the shell no longer takes input: {e}"))?;
                self.sent.lock().unwrap_or_else(|e| e.into_inner()).push_back(seq);
                Ok(())
            }
            None => Err("the shell is closed".into()),
        }
    }

    /// The lines that have finished since the last call (each once, in the order they were sent).
    pub fn finished(&self) -> Vec<Said> {
        let mut half = self.half.lock().unwrap_or_else(|e| e.into_inner());
        let mark = self.mark.as_str();
        while let Some((body, rest)) = cut(&self.out, mark) {
            let mut w = rest.split_whitespace();
            let (Some(seq), Some(rc)) = (w.next().and_then(|s| s.parse::<i64>().ok()), w.next().and_then(|s| s.parse::<i64>().ok())) else { continue };
            half.entry(seq).or_default().0 = Some((body, rc));
        }
        while let Some((body, rest)) = cut(&self.err, mark) {
            let Some(seq) = rest.split_whitespace().next().and_then(|s| s.parse::<i64>().ok()) else { continue };
            half.entry(seq).or_default().1 = Some(body);
        }
        let mut done = Vec::new();
        let mut sent = self.sent.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(&seq) = sent.front() {
            match half.get(&seq) {
                Some((Some(_), Some(_))) => {
                    let (o, e) = half.remove(&seq).unwrap();
                    let (out, rc) = o.unwrap();
                    done.push(Said { seq, out, err: e.unwrap(), rc });
                    sent.pop_front();
                }
                _ => break,
            }
        }
        done
    }

    /// The shell is gone: what the lines that never finished said so far (stdout, stderr), the shell's own exit code, and the numbers of those lines. Drains everything.
    pub fn burial(&self) -> (Vec<i64>, String, String, i64) {
        // give the reader threads the last of the pipes (the process is gone, the pipes close)
        for _ in 0..50 { if self.out_closed() { break; } std::thread::sleep(std::time::Duration::from_millis(2)); }
        let o = String::from_utf8_lossy(&std::mem::take(&mut *self.out.lock().unwrap_or_else(|e| e.into_inner()))).into_owned();
        let e = String::from_utf8_lossy(&std::mem::take(&mut *self.err.lock().unwrap_or_else(|e| e.into_inner()))).into_owned();
        let rc = self.child.lock().unwrap_or_else(|x| x.into_inner()).try_wait().ok().flatten().map(|s| s.code().map(|c| c as i64).unwrap_or(-1)).unwrap_or(-1);
        let seqs: Vec<i64> = std::mem::take(&mut *self.sent.lock().unwrap_or_else(|e| e.into_inner())).into_iter().collect();
        self.half.lock().unwrap_or_else(|e| e.into_inner()).clear();
        (seqs, o, e, rc)
    }

    fn out_closed(&self) -> bool { Arc::strong_count(&self.out) == 1 && Arc::strong_count(&self.err) == 1 }
}

/// The first marker in `buf`: what lies before it (its trailing newlines removed, like `$(...)`) and the rest of the marker's line; both are taken out of the buffer. `None` until the line is whole.
fn cut(buf: &Arc<Mutex<Vec<u8>>>, mark: &str) -> Option<(String, String)> {
    let mut b = buf.lock().unwrap_or_else(|e| e.into_inner());
    let m = mark.as_bytes();
    let at = b.windows(m.len()).position(|w| w == m)?;
    let nl = b[at..].iter().position(|c| *c == b'\n')? + at;
    let mut body: Vec<u8> = b[..at].to_vec();
    while body.last() == Some(&b'\n') { body.pop(); }   // like `$(...)`: the newlines at the end are not part of what was said
    let rest = String::from_utf8_lossy(&b[at + m.len()..nl]).into_owned();
    b.drain(..=nl);
    Some((String::from_utf8_lossy(&body).into_owned(), rest))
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
