//! The stdio MCP server Claude Code spawns (`graphlink-claude mcp --socket <path>`): it lists the seat's tools and hands each call to the peer over the local socket.
use serde_json::{json, Value as J};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};

/// a peer end of the socket: serves the tools list, hands out calls, answers when told
fn serve_socket(path: &str, tools: J) -> (std::sync::mpsc::Receiver<J>, std::sync::Arc<std::sync::Mutex<Option<std::os::unix::net::UnixStream>>>) {
    let l = UnixListener::bind(path).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let w = std::sync::Arc::new(std::sync::Mutex::new(None));
    let w2 = w.clone();
    std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        *w2.lock().unwrap() = Some(s.try_clone().unwrap());
        for line in BufReader::new(s).lines() {
            let m: J = serde_json::from_str(&line.unwrap()).unwrap();
            if m["op"] == "list" {
                let mut g = w2.lock().unwrap(); let s = g.as_mut().unwrap();
                writeln!(s, "{}", json!({"id": m["id"], "tools": tools})).unwrap();
            } else { tx.send(m).unwrap(); }
        }
    });
    (rx, w)
}

#[test]
fn the_shim_speaks_mcp_lists_the_tools_and_hands_a_call_to_the_peer_without_answering_it() {
    let dir = std::env::temp_dir().join(format!("gc-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("s").to_string_lossy().to_string();
    let specs = json!([{"type": "function", "function": {"name": "echo", "description": "d", "parameters": {"type": "object", "properties": {"text": {"type": "string"}}}}}]);
    let (calls, _w) = serve_socket(&sock, specs);
    let mut child = Command::new(env!("CARGO_BIN_EXE_graphlink-claude")).args(["mcp", "--socket", &sock]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |o: J| { writeln!(stdin, "{o}").unwrap(); stdin.flush().unwrap(); };
    let mut read = move || { let mut l = String::new(); out.read_line(&mut l).unwrap(); serde_json::from_str::<J>(&l).unwrap() };
    ask(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}));
    let r = read();
    assert_eq!(r["id"], json!(1));
    assert_eq!(r["result"]["protocolVersion"], json!("2025-03-26"), "the client's version is echoed");
    assert!(r["result"]["capabilities"]["tools"].is_object());
    ask(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let r = read();
    assert_eq!(r["result"]["tools"], json!([{"name": "echo", "description": "d", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}]));
    ask(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "echo", "arguments": {"text": "hi"}}}));
    let c = calls.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
    assert_eq!((c["name"].clone(), c["arguments"].clone()), (json!("echo"), json!({"text": "hi"})));
    ask(json!({"jsonrpc": "2.0", "id": 5, "method": "nothing/known"}));
    assert_eq!(read()["error"]["code"], json!(-32601));
    drop(ask);
    drop(stdin);
    let _ = child.wait();   // stdin closed: the shim ends
    let _ = std::fs::remove_dir_all(dir);
}
