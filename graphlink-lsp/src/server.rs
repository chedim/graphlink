//! One language server: a child process spoken to over stdio (docs/lsp.md). Sans-thread for the caller: a reader thread decodes what the server prints and `poll` takes it, so a turn never blocks on a server.
//! The server's answers are kept as they come (`answers` by request id, `diagnostics` by file uri); what they mean is the manager's (docs.rs).
use crate::rpc::{encode, Decoder};
use serde_json::{json, Value as J};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State { Starting, Ready, Exited }
impl State { pub fn word(self) -> &'static str { match self { State::Starting => "starting", State::Ready => "ready", State::Exited => "exited" } } }

pub struct Server {
    pub argv: Vec<String>,
    pub state: State,
    pub error: Option<String>,
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Result<J, String>>,
    next_id: u64,
    init_id: u64,
    /// what is to be sent once the server has answered `initialize` (it must not hear anything before)
    queued: Vec<J>,
    /// whole responses, by request id, until the caller takes them
    pub answers: HashMap<u64, J>,
    /// the last diagnostics the server published per file uri: the version it says they are for (if it says) and the list
    pub diagnostics: HashMap<String, (Option<i64>, Vec<J>)>,
}

impl Server {
    /// Starts the program and sends `initialize`. An error when the program cannot be started (it is not on this machine).
    pub fn start(argv: &[String], root_uri: &str) -> Result<Server, String> {
        let Some(program) = argv.first() else { return Err("no command".into()) };
        let mut child = Command::new(program).args(&argv[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("cannot start {}: {e}", argv.join(" ")))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let mut out = child.stdout.take().ok_or("no stdout")?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut d = Decoder::new();
            let mut buf = [0u8; 65536];
            loop {
                match out.read(&mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => {
                        d.feed(&buf[..n]);
                        loop {
                            match d.next() {
                                Ok(Some(m)) => { if tx.send(Ok(m)).is_err() { return; } }
                                Ok(None) => break,
                                Err(e) => { let _ = tx.send(Err(e)); return; }
                            }
                        }
                    }
                }
            }
        });
        let mut s = Server { argv: argv.to_vec(), state: State::Starting, error: None, child, stdin, rx, next_id: 1, init_id: 0, queued: Vec::new(), answers: HashMap::new(), diagnostics: HashMap::new() };
        s.init_id = s.next_id;
        s.next_id += 1;
        let init = json!({"jsonrpc": "2.0", "id": s.init_id, "method": "initialize", "params": {
            "processId": std::process::id(), "clientInfo": {"name": "graphlink-lsp"}, "rootUri": root_uri,
            "capabilities": {
                "textDocument": {"publishDiagnostics": {"versionSupport": true}, "synchronization": {"didSave": false}, "documentSymbol": {"hierarchicalDocumentSymbolSupport": true}},
                "workspace": {"configuration": true}
            }}});
        s.write(&init);
        Ok(s)
    }

    fn write(&mut self, msg: &J) {
        if self.state == State::Exited { return; }
        let bytes = encode(msg);
        if let Err(e) = self.stdin.write_all(&bytes).and_then(|_| self.stdin.flush()) { self.state = State::Exited; self.error = Some(format!("the language server does not take input any more: {e}")); }
    }

    /// Sends now, or after `initialize` has been answered.
    fn send(&mut self, msg: J) { if self.state == State::Starting { self.queued.push(msg); } else { self.write(&msg); } }

    pub fn notify(&mut self, method: &str, params: J) { self.send(json!({"jsonrpc": "2.0", "method": method, "params": params})); }

    /// A request; the answer is in `answers[id]` once it has come.
    pub fn request(&mut self, method: &str, params: J) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    pub fn did_open(&mut self, uri: &str, language: &str, version: i64, text: &str) {
        self.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": language, "version": version, "text": text}}));
    }
    pub fn did_change(&mut self, uri: &str, version: i64, text: &str) {
        self.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}));
    }
    pub fn did_close(&mut self, uri: &str) { self.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}})); self.diagnostics.remove(uri); }
    pub fn document_symbols(&mut self, uri: &str) -> u64 { self.request("textDocument/documentSymbol", json!({"textDocument": {"uri": uri}})) }

    /// Takes what the server said since the last turn.
    pub fn poll(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(Ok(m)) => self.handle(m),
                Ok(Err(e)) => { self.state = State::Exited; self.error = Some(e); break; }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => { if self.state != State::Exited { self.state = State::Exited; self.error.get_or_insert_with(|| "the language server closed its output".into()); } break; }
            }
        }
        if self.state != State::Exited {
            if let Ok(Some(st)) = self.child.try_wait() { self.state = State::Exited; self.error = Some(format!("the language server exited ({st})")); }
        }
    }

    fn handle(&mut self, m: J) {
        let method = m.get("method").and_then(J::as_str).map(str::to_string);
        let id = m.get("id").cloned().filter(|i| !i.is_null());
        match (method, id) {
            (Some(method), Some(id)) => {
                // a request of the server's: answer it, with nothing, so that it goes on (the configuration it asks for is not ours to give)
                let result = if method == "workspace/configuration" { J::Array(m["params"]["items"].as_array().map(|a| a.iter().map(|_| J::Null).collect()).unwrap_or_default()) } else { J::Null };
                self.write(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            (Some(method), None) => {
                if method == "textDocument/publishDiagnostics" {
                    let p = &m["params"];
                    if let Some(uri) = p["uri"].as_str() { self.diagnostics.insert(uri.to_string(), (p["version"].as_i64(), p["diagnostics"].as_array().cloned().unwrap_or_default())); }
                }
            }
            (None, Some(id)) => {
                let Some(n) = id.as_u64() else { return };
                if n == self.init_id {
                    if let Some(e) = m.get("error") { self.state = State::Exited; self.error = Some(format!("the language server refused to start: {e}")); return; }
                    self.state = State::Ready;
                    self.write(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
                    for q in std::mem::take(&mut self.queued) { self.write(&q); }
                } else { self.answers.insert(n, m); }
            }
            (None, None) => {}
        }
    }
}

impl Drop for Server { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }
