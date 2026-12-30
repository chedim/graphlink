//! The peer on the seat's side of the rings: a write to `lsp::Doc:<path>.watch` is taken or refused, the nodes of the peer are published as cells, and the peer says what it is.
mod common;
use common::*;
use graphlink_lsp::bridge::LspBridge;
use graphlink_lsp::docs::{Config, Lsp};
use serde_json::json;

fn rig(tag: &str, max_docs: usize) -> (FakeSeat, LspBridge, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("graphlink-lsp-peer-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = LspBridge::new(peer, NS, Lsp::new(Config { servers: vec![], root: Some(dir.clone()), max_docs }, NS));
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b, dir)
}
fn run(seat: &mut FakeSeat, b: &mut LspBridge, n: usize) { for _ in 0..n { b.tick(1_000.0).unwrap(); seat.pump(); std::thread::sleep(std::time::Duration::from_millis(10)); } }

#[test]
fn the_peer_says_what_it_is_on_its_about_entity() {
    let (mut seat, mut b, _d) = rig("about", 4);
    run(&mut seat, &mut b, 10);
    let text = seat.cell("lsp::About:main", "text").expect("the peer publishes its help text");
    let t = text.as_str().unwrap();
    for want in ["lsp::Doc:", "lsp::Server:", "argv", "retire", "diagnostics", "symbols", "ready"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
    assert!(seat.cell("lsp::About:main", "doc").unwrap().as_str().unwrap().len() < 200);
}

#[test]
fn creating_a_doc_watches_the_file_and_deleting_it_stops() {
    let (mut seat, mut b, dir) = rig("watch", 4);
    let path = dir.join("n.txt");
    std::fs::write(&path, "hi\n").unwrap();
    let eid = format!("lsp::Doc:{}", path.display());
    seat.write("w1", &eid, "", json!({"props": {}}));
    run(&mut seat, &mut b, 15);
    assert_eq!(seat.cell(&eid, "path"), Some(json!(path.to_str().unwrap())));
    assert_eq!(seat.cell(&eid, "ready"), Some(json!(true)));
    seat.write("w2", &eid, "retire", json!(true));
    run(&mut seat, &mut b, 15);
    assert!(seat.cell(&eid, "path").is_none(), "a deleted doc is retired");
}

#[test]
fn a_server_is_created_edited_and_deleted_like_any_entity() {
    let (mut seat, mut b, _d) = rig("server", 4);
    seat.write("w1", "lsp::Server:py", "", json!({"props": {"exts": ["py"], "argv": ["pyright-langserver", "--stdio"]}}));
    run(&mut seat, &mut b, 15);
    assert_eq!(seat.cell("lsp::Server:py", "state"), Some(json!("idle")), "nothing is started before a file needs it");
    assert_eq!(seat.cell("lsp::Server:py", "command"), Some(json!("pyright-langserver --stdio")));
    assert_eq!(seat.cell("lsp::Server:py", "exts"), Some(json!(["py"])));
    seat.write("w2", "lsp::Server:py", "argv", json!(["pyright-langserver", "--stdio", "--verbose"]));
    run(&mut seat, &mut b, 15);
    assert_eq!(seat.cell("lsp::Server:py", "command"), Some(json!("pyright-langserver --stdio --verbose")), "an edit changes the connection");
    seat.write("w3", "lsp::Server:py", "retire", json!(true));
    run(&mut seat, &mut b, 15);
    assert!(seat.cell("lsp::Server:py", "state").is_none(), "a deleted server is retired");
}

#[test]
fn a_write_that_cannot_be_taken_is_refused_in_its_receipt_with_the_reason() {
    let (mut seat, mut b, dir) = rig("refuse", 4);
    seat.write("w1", &format!("lsp::Doc:{}", dir.join("gone.py").display()), "", json!({"props": {}}));
    seat.write("w2", "lsp::Doc:/x", "ready", json!(true));
    seat.write("w3", "lsp::Server:a", "", json!({"props": {"exts": ["py"]}}));
    seat.write("w4", "lsp::Server:b", "", json!({"props": {"exts": ["py"], "argv": ["x"]}}));
    seat.write("w5", "lsp::Server:c", "", json!({"props": {"exts": ["py"], "argv": ["y"]}}));
    run(&mut seat, &mut b, 15);
    let refusals: Vec<(String, Option<String>)> = seat.events.iter().filter_map(|e| match e { graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused }) => Some((wid.clone(), refused.clone())), _ => None }).collect();
    let by = |w: &str| refusals.iter().find(|(x, _)| x == w).unwrap_or_else(|| panic!("no receipt for {w}: {refusals:?}")).1.clone();
    assert!(by("w1").unwrap().contains("no such file"), "{refusals:?}");
    assert!(by("w2").unwrap().contains("read-only"), "{refusals:?}");
    assert!(by("w3").unwrap().contains("argv"), "a server needs a command: {refusals:?}");
    assert_eq!(by("w4"), None, "a complete one is taken");
    assert!(by("w5").unwrap().contains("already served"), "{refusals:?}");
}

#[test]
fn a_server_made_by_two_separate_writes_exists_once_it_has_both_exts_and_argv() {
    let (mut seat, mut b, _d) = rig("twowrites", 4);
    seat.write("w1", "lsp::Server:py", "argv", json!(["pyright-langserver", "--stdio"]));
    run(&mut seat, &mut b, 10);
    assert!(seat.cell("lsp::Server:py", "state").is_none(), "half a server is not a server yet");
    seat.write("w2", "lsp::Server:py", "exts", json!(["py"]));
    run(&mut seat, &mut b, 10);
    assert_eq!(seat.cell("lsp::Server:py", "state"), Some(json!("idle")), "both are there: the server is made");
    let refusals: Vec<Option<String>> = seat.events.iter().filter_map(|e| match e { graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { refused, .. }) => Some(refused.clone()), _ => None }).collect();
    assert!(refusals.iter().all(Option::is_none), "neither write was refused: {refusals:?}");
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`): a Server is made when both `exts` and `argv` are in.
#[test]
fn a_server_made_by_writing_its_props_one_by_one_is_the_one_made_by_a_create() {
    let (mut seat, mut b, _d) = rig("server-props", 4);
    seat.write("w1", "lsp::Server:py", "exts", json!(["py"]));
    seat.write("w2", "lsp::Server:py", "argv", json!(["pyright-langserver", "--stdio"]));
    run(&mut seat, &mut b, 15);
    assert_eq!(seat.cell("lsp::Server:py", "state"), Some(json!("idle")));
    assert_eq!(seat.cell("lsp::Server:py", "command"), Some(json!("pyright-langserver --stdio")));
    assert_eq!(seat.cell("lsp::Server:py", "exts"), Some(json!(["py"])));
}

/// The seat sends the writes of one setter run as ONE batch: the Server is made, one receipt.
#[test]
fn a_server_sent_as_one_batch_is_made_with_one_receipt() {
    let (mut seat, mut b, _d) = rig("server-batch", 4);
    seat.write_batch("b1", &[("lsp::Server:py", "exts", json!(["py"])), ("lsp::Server:py", "argv", json!(["pyright-langserver", "--stdio"]))]);
    run(&mut seat, &mut b, 15);
    assert_eq!(seat.receipts("b1"), vec![None]);
    assert_eq!(seat.cell("lsp::Server:py", "state"), Some(json!("idle")));
}

#[test]
fn a_refused_batch_makes_no_server() {
    let (mut seat, mut b, _d) = rig("srv-bref", 4);
    seat.write_batch("b1", &[("lsp::Server:rr", "exts", json!(["py"])), ("lsp::Server:rr", "argv", json!("not a list"))]);
    run(&mut seat, &mut b, 15);
    let r = seat.receipts("b1");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    seat.write_batch("b2", &[("lsp::Server:rr", "argv", json!(["x"])), ("lsp::Server:rr", "retire", json!(false))]);
    run(&mut seat, &mut b, 15);
    assert_eq!(seat.cell("lsp::Server:rr", "state"), None, "the first batch left no half-written exts to complete it");
}
