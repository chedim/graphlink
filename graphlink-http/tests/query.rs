//! A Query entity is a web search (README.md): created with `text` and optional `site`, `recent`, `count`, answered on its props. The search service is a local fake that checks what the peer sends and answers like Tavily; no real network, no real key. The key is the vault secret `tavily`, read from a `Memory` store the peer is given (never the machine's).
mod common;
use common::*;
use graphlink_http::bridge::Bridge;
use graphlink_vault::{Memory, Store};
use std::sync::Arc;
use serde_json::{json, Value as J};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// the environment is the process's: the tests of this file take turns
static ENV: Mutex<()> = Mutex::new(());
const KEY: &str = "tvly-fake-key-0123456789";

fn rig(tag: &str) -> (FakeSeat, Bridge) { rig_with(tag, Some(KEY)) }
/// a peer whose store holds the secret `tavily` = `key` (or nothing)
fn rig_with(tag: &str, key: Option<&str>) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let store = Arc::new(Memory::default());
    if let Some(k) = key { store.set("tavily", k).unwrap(); }
    let mut b = Bridge::with_store(peer, NS, store);
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b)
}
/// serves one connection with `reply`; gives (url, the request it read)
fn server(reply: Vec<u8>) -> (String, std::thread::JoinHandle<String>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/search", l.local_addr().unwrap());
    let h = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut got = Vec::new(); let mut buf = [0u8; 4096];
        loop {
            let n = s.read(&mut buf).unwrap(); got.extend_from_slice(&buf[..n]);
            let t = String::from_utf8_lossy(&got).to_string();
            if let Some(i) = t.find("\r\n\r\n") {
                let want = t[..i].lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                if got.len() >= i + 4 + want { break; }
            }
        }
        s.write_all(&reply).unwrap();
        String::from_utf8_lossy(&got).to_string()
    });
    (url, h)
}
fn json_reply(status: &str, body: &str) -> Vec<u8> { format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes() }
fn wait(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str, want: J) {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if seat.cell(eid, prop) == Some(want.clone()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", seat.cell(eid, prop));
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn refused(seat: &FakeSeat, w: &str) -> bool { seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == w)) }
fn body_of(req: &str) -> J { serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap() }
/// the date `days` ago (UTC) as YYYY-MM-DD, by the civil-from-days rule
fn date_ago(days: u64) -> String {
    let d = (SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 86400) as i64 - days as i64 + 719468;
    let era = d.div_euclid(146097); let doe = d.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, day)
}
const ANSWER: &str = r#"{"query":"q","results":[{"title":"A page","url":"https://a.test/x","content":"about a","score":0.9,"raw_content":null},{"title":"B page","url":"https://b.test/y","content":"about b","score":0.5}],"response_time":0.1}"#;

#[test]
fn a_query_sends_what_is_written_and_publishes_title_url_snippet() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let (url, srv) = server(json_reply("200 OK", ANSWER));
    std::env::set_var("GRAPHLINK_SEARCH_URL", &url);
    let (mut seat, mut b) = rig("hq-ok");
    seat.write("w1", "http::Query:a", "", json!({"cls": "Query", "props": {"text": "rust news", "site": ["a.test", "b.test"], "recent": 3, "count": 2}}));
    wait(&mut seat, &mut b, "http::Query:a", "finished", json!(true));
    assert_eq!(seat.cell("http::Query:a", "status"), Some(json!("ok")));
    assert_eq!(seat.cell("http::Query:a", "results"), Some(json!([{"title": "A page", "url": "https://a.test/x", "snippet": "about a"}, {"title": "B page", "url": "https://b.test/y", "snippet": "about b"}])));
    assert_eq!(seat.cell("http::Query:a", "error"), None);
    let req = srv.join().unwrap();
    assert!(req.starts_with("POST /search HTTP/1.1\r\n"), "{req}");
    assert!(req.contains(&format!("Authorization: Bearer {KEY}\r\n")) && req.to_lowercase().contains("content-type: application/json\r\n"), "{req}");
    assert_eq!(body_of(&req), json!({"query": "rust news", "include_domains": ["a.test", "b.test"], "start_date": date_ago(3), "max_results": 2}));
}

#[test]
fn what_is_not_written_is_not_sent_and_a_single_site_is_a_list_of_one() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let (url, srv) = server(json_reply("200 OK", r#"{"results":[]}"#));
    std::env::set_var("GRAPHLINK_SEARCH_URL", &url);
    let (mut seat, mut b) = rig("hq-bare");
    seat.write("w1", "http::Query:b", "", json!({"cls": "Query", "props": {"text": "only text"}}));
    wait(&mut seat, &mut b, "http::Query:b", "finished", json!(true));
    assert_eq!(seat.cell("http::Query:b", "results"), Some(json!([])));
    assert_eq!(body_of(&srv.join().unwrap()), json!({"query": "only text"}));
    let (url, srv) = server(json_reply("200 OK", r#"{"results":[]}"#));
    std::env::set_var("GRAPHLINK_SEARCH_URL", &url);
    seat.write("w2", "http::Query:c", "", json!({"cls": "Query", "props": {"text": "t", "site": "a.test"}}));
    wait(&mut seat, &mut b, "http::Query:c", "finished", json!(true));
    assert_eq!(body_of(&srv.join().unwrap()), json!({"query": "t", "include_domains": ["a.test"]}));
}

#[test]
fn a_key_that_is_not_set_is_an_error_in_plain_words_and_nothing_is_sent() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let l = TcpListener::bind("127.0.0.1:0").unwrap(); l.set_nonblocking(true).unwrap();
    std::env::set_var("GRAPHLINK_SEARCH_URL", format!("http://{}/search", l.local_addr().unwrap()));
    let (mut seat, mut b) = rig_with("hq-nokey", None);
    seat.write("w1", "http::Query:n", "", json!({"cls": "Query", "props": {"text": "t"}}));
    wait(&mut seat, &mut b, "http::Query:n", "status", json!("error"));
    assert_eq!(seat.cell("http::Query:n", "finished"), Some(json!(true)));
    let why = seat.cell("http::Query:n", "error").unwrap().to_string();
    assert!(why.contains("tavily") && why.contains("vault::Secret:tavily") && !why.contains(KEY), "{why}");
    assert!(l.accept().is_err(), "no request was made");
}

#[test]
fn the_environment_is_no_key_only_the_vault_secret_is() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let l = TcpListener::bind("127.0.0.1:0").unwrap(); l.set_nonblocking(true).unwrap();
    std::env::set_var("GRAPHLINK_SEARCH_URL", format!("http://{}/search", l.local_addr().unwrap()));
    std::env::set_var("TAVILY_API_KEY", KEY);
    let (mut seat, mut b) = rig_with("hq-envkey", None);
    seat.write("w1", "http::Query:e", "", json!({"cls": "Query", "props": {"text": "t"}}));
    wait(&mut seat, &mut b, "http::Query:e", "status", json!("error"));
    std::env::remove_var("TAVILY_API_KEY");
    assert!(l.accept().is_err(), "no request was made");
}

#[test]
fn a_refusal_of_the_service_is_an_error_that_does_not_carry_the_key() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let (url, _srv) = server(json_reply("401 Unauthorized", &format!(r#"{{"detail":{{"error":"Unauthorized: invalid API key {KEY}"}}}}"#)));
    std::env::set_var("GRAPHLINK_SEARCH_URL", &url);
    let (mut seat, mut b) = rig("hq-refused");
    seat.write("w1", "http::Query:r", "", json!({"cls": "Query", "props": {"text": "t"}}));
    wait(&mut seat, &mut b, "http::Query:r", "status", json!("error"));
    let why = seat.cell("http::Query:r", "error").unwrap().to_string();
    assert!(why.contains("401") && why.contains("refused"), "{why}");
    assert!(!why.contains(KEY), "the key is on no entity: {why}");
    assert_eq!(seat.cell("http::Query:r", "results"), None);
}

#[test]
fn no_network_is_an_error_and_a_query_is_made_once_and_forgotten_on_removal() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let dead = { let l = TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap() };
    std::env::set_var("GRAPHLINK_SEARCH_URL", format!("http://{dead}/search"));
    let (mut seat, mut b) = rig("hq-down");
    seat.write("w1", "http::Query:d", "", json!({"cls": "Query", "props": {"text": "t"}}));
    wait(&mut seat, &mut b, "http::Query:d", "status", json!("error"));
    assert!(seat.cell("http::Query:d", "error").unwrap().as_str().unwrap().contains("network"));
    seat.write("w2", "http::Query:d", "text", json!("again"));   // not writable after creation
    seat.write("w3", "http::Query:d", "", json!({"cls": "Query", "props": {"text": "t"}}));   // the same name again
    for _ in 0..20 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(refused(&seat, "w2") && refused(&seat, "w3"));
    seat.write("w4", "http::Query:d", "", J::Null);
    for _ in 0..40 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert_eq!(seat.cell("http::Query:d", "status"), None, "removed entity is gone");
    seat.write("w5", "http::Query:e", "", json!({"cls": "Query", "props": {}}));   // no text
    for _ in 0..20 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(refused(&seat, "w5"), "a question is needed");
}

#[test]
fn a_query_in_flight_at_shutdown_is_answered_with_an_error() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let l = TcpListener::bind("127.0.0.1:0").unwrap();   // accepts nothing, answers nothing
    std::env::set_var("GRAPHLINK_SEARCH_URL", format!("http://{}/search", l.local_addr().unwrap()));
    let (mut seat, mut b) = rig("hq-bye");
    seat.write("w1", "http::Query:s", "", json!({"cls": "Query", "props": {"text": "t"}}));
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert_eq!(seat.cell("http::Query:s", "finished"), Some(json!(false)), "the slow call does not hold the turn");
    b.shutdown();
    for _ in 0..10 { seat.pump(); }
    assert_eq!(seat.cell("http::Query:s", "status"), Some(json!("error")));
    assert_eq!(seat.cell("http::Query:s", "finished"), Some(json!(true)));
    assert!(seat.cell("http::Query:s", "error").unwrap().as_str().unwrap().contains("stopp"));
}

#[test]
fn the_help_names_query_its_properties_the_key_and_fetch_as_text() {
    let (seat, _b) = rig("hq-about");
    let t = seat.cell("http::About:main", "text").unwrap(); let t = t.as_str().unwrap();
    for want in ["http::Query:<name>", "text", "site", "recent", "count", "results", "snippet", "vault::Secret:tavily", "GRAPHLINK_SEARCH_URL", "as text"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
}

#[test]
fn a_query_made_by_writing_its_props_one_by_one_is_one_search_after_the_last_write() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let (url, srv) = server(json_reply("200 OK", ANSWER));
    std::env::set_var("GRAPHLINK_SEARCH_URL", &url);
    let (mut seat, mut b) = rig("hq-props");
    seat.write("w1", "http::Query:pp", "text", json!("rust news"));
    seat.write("w2", "http::Query:pp", "count", json!(2));
    wait(&mut seat, &mut b, "http::Query:pp", "finished", json!(true));
    assert!(!refused(&seat, "w1") && !refused(&seat, "w2"));
    assert_eq!(seat.cell("http::Query:pp", "status"), Some(json!("ok")));
    let sent = body_of(&srv.join().unwrap());
    assert_eq!(sent["query"], json!("rust news"));
    assert_eq!(sent["max_results"], json!(2));
}

#[test]
fn a_query_written_without_text_is_made_as_an_error_not_silence() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let (mut seat, mut b) = rig("hq-notext");
    seat.write("w1", "http::Query:nt", "count", json!(2));
    wait(&mut seat, &mut b, "http::Query:nt", "status", json!("error"));
    assert!(seat.cell("http::Query:nt", "error").unwrap().to_string().contains("text"));
}
