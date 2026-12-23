//! A Fetch entity as a record: creating it makes the request, and the response is read from its props (README.md). The server is a local listener.
mod common;
use common::*;
use graphlink_http::bridge::Bridge;
use serde_json::{json, Value as J};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

fn rig(tag: &str) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS);
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b)
}
/// serves `replies` one connection each, and gives back the requests it read
fn server(replies: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let h = std::thread::spawn(move || {
        let mut seen = vec![];
        for r in replies {
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new(); let mut buf = [0u8; 4096];
            loop {   // the head, then as many body bytes as it announces
                let n = s.read(&mut buf).unwrap(); got.extend_from_slice(&buf[..n]);
                let t = String::from_utf8_lossy(&got).to_string();
                if let Some(i) = t.find("\r\n\r\n") {
                    let want = t[..i].lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                    if got.len() >= i + 4 + want { break; }
                }
            }
            seen.push(String::from_utf8_lossy(&got).to_string());
            s.write_all(&r).unwrap();
        }
        seen
    });
    (url, h)
}
fn wait(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str, want: J) {
    let end = Instant::now() + Duration::from_secs(8);
    let r = seat.reader();
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if cell(&r, eid, prop) == Some(want.clone()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", cell(&r, eid, prop));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn creating_a_fetch_makes_the_request_and_the_response_is_on_the_entity() {
    let (url, srv) = server(vec![b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec()]);
    let (mut seat, mut b) = rig("hf-get");
    seat.write("w1", "http::Fetch:a", "", json!({"cls": "Fetch", "props": {"url": format!("{url}/x?y=1"), "method": "post", "body": "ping", "headers": {"X-A": "b"}}}));
    wait(&mut seat, &mut b, "http::Fetch:a", "finished", json!(true));
    let r = seat.reader();
    assert_eq!(cell(&r, "http::Fetch:a", "status"), Some(json!("ok")));
    assert_eq!(cell(&r, "http::Fetch:a", "http_status"), Some(json!(200)));
    assert_eq!(cell(&r, "http::Fetch:a", "body"), Some(json!("hello")));
    assert_eq!(cell(&r, "http::Fetch:a", "headers"), Some(json!({"content-type": "text/plain", "content-length": "5", "connection": "close"})));
    assert!(cell(&r, "http::Fetch:a", "ms").is_some() && cell(&r, "http::Fetch:a", "started").is_some());
    let got = srv.join().unwrap().remove(0);
    assert!(got.starts_with("POST /x?y=1 HTTP/1.1\r\n") && got.contains("X-A: b\r\n") && got.contains("Content-Length: 4\r\n") && got.ends_with("ping"), "{got}");
}

#[test]
fn a_streamed_chunked_response_is_chunks_on_the_entity_in_whole_lines() {
    let body = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n6\r\none\ntw\r\n6\r\no\nthre\r\n2\r\ne\n\r\n0\r\n\r\n".to_vec();
    let (url, _srv) = server(vec![body]);
    let (mut seat, mut b) = rig("hf-stream");
    seat.write("w1", "http::Fetch:s", "", json!({"cls": "Fetch", "props": {"url": url, "stream": true, "lines": true}}));
    wait(&mut seat, &mut b, "http::Fetch:s", "finished", json!(true));
    let r = seat.reader();
    assert_eq!(cell(&r, "http::Fetch:s", "chunks"), Some(json!(["one\n", "two\n", "three\n"])));
    assert_eq!(cell(&r, "http::Fetch:s", "body"), None, "a stream without keep has no body");
}

#[test]
fn a_failed_request_is_an_error_on_the_entity_and_removal_retires_it() {
    let (mut seat, mut b) = rig("hf-err");
    let dead = { let l = TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap() };   // closed again: nothing listens
    seat.write("w1", "http::Fetch:e", "", json!({"cls": "Fetch", "props": {"url": format!("http://{dead}/")}}));
    wait(&mut seat, &mut b, "http::Fetch:e", "status", json!("error"));
    assert!(cell(&seat.reader(), "http::Fetch:e", "error").is_some());
    seat.write("w2", "http::Fetch:e", "", J::Null);
    for _ in 0..40 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert_eq!(cell(&seat.reader(), "http::Fetch:e", "status"), None, "removed entity is gone");
}

#[test]
fn https_and_other_writes_are_refused() {
    let (mut seat, mut b) = rig("hf-refuse");
    seat.write("w1", "http::Fetch:t", "", json!({"cls": "Fetch", "props": {"url": "https://localhost/"}}));
    wait(&mut seat, &mut b, "http::Fetch:t", "status", json!("error"));
    seat.write("w2", "http::Fetch:t", "url", json!("http://x/"));
    for _ in 0..20 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let refused = seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == "w2"));
    assert!(refused, "a write after the request was made is refused");
}

#[test]
fn bearer_comes_from_the_environment_and_is_masked_in_the_response() {
    std::env::set_var("GL_HTTP_TEST_KEY", "sk-0123456789abcdefXYZ");
    let (url, srv) = server(vec![b"HTTP/1.1 200 OK\r\nContent-Length: 31\r\nConnection: close\r\n\r\nyou sent sk-0123456789abcdefXYZ"[..].to_vec()]);
    let (mut seat, mut b) = rig("hf-bearer");
    seat.write("w1", "http::Fetch:k", "", json!({"cls": "Fetch", "props": {"url": url, "bearer_env": "GL_HTTP_TEST_KEY"}}));
    wait(&mut seat, &mut b, "http::Fetch:k", "finished", json!(true));
    let r = seat.reader();
    assert!(!cell(&r, "http::Fetch:k", "body").unwrap().as_str().unwrap().contains("sk-0123"), "the secret is masked");
    assert!(srv.join().unwrap()[0].contains("Authorization: Bearer sk-0123456789abcdefXYZ\r\n"));
}
