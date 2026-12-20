//! The LSP side against a real language server (pyright): a watched file gets its diagnostics and its outline, a changed file gets them again, and the answers of "no server",
//! "no such file" and "too many files" are explicit. Needs `pyright-langserver` on the PATH (the test says so and returns when it is not there).
use graphlink_lsp::docs::{Config, Lsp, ServerCfg};
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

fn pyright() -> Option<String> {
    let out = std::process::Command::new("which").arg("pyright-langserver").output().ok()?;
    if out.status.success() { Some(String::from_utf8_lossy(&out.stdout).trim().to_string()) } else { None }
}
fn tmp(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("graphlink-lsp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}
fn cfg(dir: &std::path::Path, bin: Option<&str>, max_docs: usize) -> Config {
    Config { servers: bin.map(|b| vec![ServerCfg { name: "pyright".into(), exts: vec!["py".into()], argv: vec![b.to_string(), "--stdio".to_string()] }]).unwrap_or_default(), root: Some(dir.to_path_buf()), max_docs, val_cap: 4096 }
}
fn node(nodes: &[graphlink_os::observe::Node], eid: &str) -> Option<serde_json::Map<String, J>> {
    nodes.iter().find(|n| n.eid == eid).map(|n| n.props.iter().cloned().collect())
}
/// tick until the doc is ready (or the time is up)
fn until_ready(lsp: &mut Lsp, eid: &str, secs: u64, version: i64) -> serde_json::Map<String, J> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let nodes = lsp.tick(1.0);
        if let Some(p) = node(&nodes, eid) { if p.get("ready") == Some(&json!(true)) && p.get("version") == Some(&json!(version)) { return p; } }
        assert!(Instant::now() < end, "{eid} was never ready at version {version}: {:?}", node(&nodes, eid));
        std::thread::sleep(Duration::from_millis(50));
    }
}

const SRC: &str = "def f(x: int) -> int:\n    return x\n\n\nclass K:\n    def m(self) -> None: ...\n\n\ny: int = \"s\"\n";

#[test]
fn a_watched_python_file_gets_its_diagnostics_and_its_outline_from_pyright() {
    let Some(bin) = pyright() else { eprintln!("pyright-langserver is not on the PATH: skipped"); return };
    let dir = tmp("py1");
    let path = dir.join("m.py");
    std::fs::write(&path, SRC).unwrap();
    let mut lsp = Lsp::new(cfg(&dir, Some(&bin), 4), "lsp");
    lsp.watch(path.to_str().unwrap()).expect("the watch is taken");
    let eid = format!("lsp::Doc:{}", path.display());
    let p = until_ready(&mut lsp, &eid, 120, 1);
    assert_eq!(p["server"], json!("pyright"));
    assert_eq!(p["path"], json!(path.to_str().unwrap()));
    let d = p["diagnostics"].as_array().unwrap();
    assert_eq!(d.len(), 1, "one error in the file: {d:?}");
    assert_eq!((d[0]["severity"].clone(), d[0]["line"].clone()), (json!("error"), json!(9)), "on line 9, counted from 1: {:?}", d[0]);
    assert!(d[0]["message"].as_str().unwrap().contains("declared type \"int\""), "{:?}", d[0]);
    assert_eq!((d[0]["col"].clone(), d[0]["code"].clone()), (json!(10), json!("reportAssignmentType")), "{:?}", d[0]);
    let s = p["symbols"].as_array().unwrap();
    let find = |n: &str| s.iter().find(|x| x["name"] == json!(n)).unwrap_or_else(|| panic!("no symbol {n}: {s:?}")).clone();
    assert_eq!((find("f")["kind"].clone(), find("f")["line"].clone(), find("f")["end_line"].clone()), (json!("function"), json!(1), json!(2)));
    assert_eq!(find("K")["kind"], json!("class"));
    assert_eq!((find("m")["kind"].clone(), find("m")["parent"].clone()), (json!("method"), json!("K")), "a member names its parent");
    let sv = node(&lsp.tick(1.0), "lsp::Server:pyright").expect("the server has a node");
    assert_eq!(sv["state"], json!("ready"));
}

#[test]
fn a_changed_file_is_sent_again_and_its_answers_are_new() {
    let Some(bin) = pyright() else { eprintln!("pyright-langserver is not on the PATH: skipped"); return };
    let dir = tmp("py2");
    let path = dir.join("m.py");
    std::fs::write(&path, SRC).unwrap();
    let mut lsp = Lsp::new(cfg(&dir, Some(&bin), 4), "lsp");
    lsp.watch(path.to_str().unwrap()).unwrap();
    let eid = format!("lsp::Doc:{}", path.display());
    until_ready(&mut lsp, &eid, 120, 1);
    std::thread::sleep(Duration::from_millis(1100));   // the modification time has a resolution
    std::fs::write(&path, SRC.replace("\"s\"", "3") + "\ndef g() -> None: ...\n").unwrap();
    let p = until_ready(&mut lsp, &eid, 120, 2);
    assert_eq!(p["diagnostics"], json!([]), "the error is gone with the change");
    assert!(p["symbols"].as_array().unwrap().iter().any(|x| x["name"] == json!("g")), "the new function is in the outline: {:?}", p["symbols"]);
}

#[test]
fn a_file_no_server_is_configured_for_is_ready_with_the_reason_and_a_missing_file_is_refused() {
    let dir = tmp("none");
    let path = dir.join("notes.txt");
    std::fs::write(&path, "hello\n").unwrap();
    let mut lsp = Lsp::new(cfg(&dir, None, 4), "lsp");
    lsp.watch(path.to_str().unwrap()).expect("a file without a server is still watched: the answer is none");
    let p = until_ready(&mut lsp, &format!("lsp::Doc:{}", path.display()), 5, 1);
    assert_eq!(p["error"], json!("no language server for .txt"));
    assert_eq!((p["diagnostics"].clone(), p["symbols"].clone()), (json!([]), json!([])));
    let e = lsp.watch(dir.join("gone.py").to_str().unwrap()).unwrap_err();
    assert!(e.contains("no such file"), "{e}");
    let e = lsp.watch(dir.to_str().unwrap()).unwrap_err();
    assert!(e.contains("not a file"), "{e}");
}

#[test]
fn a_watch_over_the_limit_is_refused_and_an_unwatch_makes_room() {
    let dir = tmp("lim");
    let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
    std::fs::write(&a, "a").unwrap(); std::fs::write(&b, "b").unwrap();
    let mut lsp = Lsp::new(cfg(&dir, None, 1), "lsp");
    lsp.watch(a.to_str().unwrap()).unwrap();
    assert!(lsp.watch(b.to_str().unwrap()).unwrap_err().contains("limit"), "the owner's number is the limit");
    lsp.unwatch(a.to_str().unwrap());
    lsp.watch(b.to_str().unwrap()).expect("room again");
    let nodes = lsp.tick(1.0);
    assert!(node(&nodes, &format!("lsp::Doc:{}", a.display())).is_none(), "an unwatched doc is not live");
}

#[test]
fn a_program_that_is_not_there_is_a_server_in_the_state_absent_and_its_docs_say_so() {
    let dir = tmp("abs");
    let path = dir.join("m.py");
    std::fs::write(&path, "x = 1\n").unwrap();
    let mut lsp = Lsp::new(Config { servers: vec![ServerCfg { name: "ghost".into(), exts: vec!["py".into()], argv: vec!["/no/such/program".into()] }], root: Some(dir.clone()), max_docs: 4, val_cap: 4096 }, "lsp");
    lsp.watch(path.to_str().unwrap()).unwrap();
    let nodes = lsp.tick(1.0);
    let sv = node(&nodes, "lsp::Server:ghost").expect("the server has a node");
    assert_eq!(sv["state"], json!("absent"));
    assert!(sv["error"].as_str().unwrap().contains("/no/such/program"), "{:?}", sv["error"]);
    let p = node(&nodes, &format!("lsp::Doc:{}", path.display())).unwrap();
    assert_eq!(p["ready"], json!(true), "the answer is final: there is no server");
    assert!(p["error"].as_str().unwrap().contains("not on this machine"), "{:?}", p["error"]);
}

#[test]
fn a_server_connected_after_the_file_was_watched_serves_it_from_then_on_and_a_disconnect_takes_it_away() {
    let Some(bin) = pyright() else { eprintln!("pyright-langserver is not on the PATH: skipped"); return };
    let dir = tmp("late");
    let path = dir.join("m.py");
    std::fs::write(&path, SRC).unwrap();
    let mut lsp = Lsp::new(cfg(&dir, None, 4), "lsp");
    lsp.watch(path.to_str().unwrap()).unwrap();
    let eid = format!("lsp::Doc:{}", path.display());
    assert_eq!(until_ready(&mut lsp, &eid, 5, 1)["error"], json!("no language server for .py"));
    lsp.connect("pyright", vec!["py".into()], vec![bin, "--stdio".into()]).expect("a connection is made");
    assert!(lsp.connect("other", vec!["py".into()], vec!["x".into()]).unwrap_err().contains("already served"), "one connection per extension");
    assert!(lsp.connect("empty", vec![], vec!["x".into()]).is_err() && lsp.connect("empty", vec!["rs".into()], vec![]).is_err());
    let p = until_ready(&mut lsp, &eid, 120, 1);
    assert_eq!(p["server"], json!("pyright"));
    assert_eq!(p["error"], J::Null, "the old reason is gone");
    assert_eq!(p["diagnostics"].as_array().unwrap().len(), 1, "{:?}", p["diagnostics"]);
    lsp.disconnect("pyright");
    let p = until_ready(&mut lsp, &eid, 5, 1);
    assert_eq!(p["error"], json!("no language server for .py"));
    assert_eq!(p["diagnostics"], json!([]));
    assert!(node(&lsp.tick(1.0), "lsp::Server:pyright").is_none(), "a disconnected server is not live");
}
