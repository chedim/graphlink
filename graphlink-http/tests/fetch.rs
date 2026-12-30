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
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if seat.cell(eid, prop) == Some(want.clone()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", seat.cell(eid, prop));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn creating_a_fetch_makes_the_request_and_the_response_is_on_the_entity() {
    let (url, srv) = server(vec![b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec()]);
    let (mut seat, mut b) = rig("hf-get");
    seat.write("w1", "http::Fetch:a", "", json!({"cls": "Fetch", "props": {"url": format!("{url}/x?y=1"), "method": "post", "body": "ping", "headers": {"X-A": "b"}}}));
    wait(&mut seat, &mut b, "http::Fetch:a", "finished", json!(true));
    assert_eq!(seat.cell("http::Fetch:a", "status"), Some(json!("ok")));
    assert_eq!(seat.cell("http::Fetch:a", "http_status"), Some(json!(200)));
    assert_eq!(seat.cell("http::Fetch:a", "body"), Some(json!("hello")));
    assert_eq!(seat.cell("http::Fetch:a", "headers"), Some(json!({"content-type": "text/plain", "content-length": "5", "connection": "close"})));
    assert!(seat.cell("http::Fetch:a", "ms").is_some() && seat.cell("http::Fetch:a", "started").is_some());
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
    assert_eq!(seat.cell("http::Fetch:s", "chunks"), Some(json!(["one\n", "two\n", "three\n"])));
    assert_eq!(seat.cell("http::Fetch:s", "body"), None, "a stream without keep has no body");
}

#[test]
fn a_failed_request_is_an_error_on_the_entity_and_removal_retires_it() {
    let (mut seat, mut b) = rig("hf-err");
    let dead = { let l = TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap() };   // closed again: nothing listens
    seat.write("w1", "http::Fetch:e", "", json!({"cls": "Fetch", "props": {"url": format!("http://{dead}/")}}));
    wait(&mut seat, &mut b, "http::Fetch:e", "status", json!("error"));
    assert!(seat.cell("http::Fetch:e", "error").is_some());
    seat.write("w2", "http::Fetch:e", "", J::Null);
    for _ in 0..40 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert_eq!(seat.cell("http::Fetch:e", "status"), None, "removed entity is gone");
}

#[test]
fn a_write_after_creation_is_refused() {
    let (mut seat, mut b) = rig("hf-refuse");
    seat.write("w1", "http::Fetch:t", "", json!({"cls": "Fetch", "props": {"url": "https://127.0.0.1:1/"}}));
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
    assert!(!seat.cell("http::Fetch:k", "body").unwrap().as_str().unwrap().contains("sk-0123"), "the secret is masked");
    assert!(srv.join().unwrap()[0].contains("Authorization: Bearer sk-0123456789abcdefXYZ\r\n"));
}

/// a one-connection TLS server with a fresh self-signed certificate for 127.0.0.1; gives (url, certificate PEM, handle)
fn tls_server(reply: Vec<u8>) -> (String, String, std::thread::JoinHandle<()>) {
    use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).unwrap().self_signed(&key).unwrap();
    let pem = cert.pem();
    let der = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
    let kd = PrivateKeyDer::from_pem_slice(key.serialize_pem().as_bytes()).unwrap();
    let cfg = std::sync::Arc::new(rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(vec![der], kd).unwrap());
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", l.local_addr().unwrap());
    let h = std::thread::spawn(move || {
        let (tcp, _) = l.accept().unwrap();
        let mut st = rustls::StreamOwned::new(rustls::ServerConnection::new(cfg).unwrap(), tcp);
        let mut got = Vec::new(); let mut buf = [0u8; 4096];
        while !got.windows(4).any(|w| w == b"\r\n\r\n") { match st.read(&mut buf) { Ok(0) | Err(_) => return, Ok(n) => got.extend_from_slice(&buf[..n]) } }
        let _ = st.write_all(&reply); let _ = st.flush();
        st.conn.send_close_notify(); let _ = st.flush();
    });
    (url, pem, h)
}

#[test]
fn https_is_checked_against_the_roots_and_the_ca_pem_the_request_names() {
    let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec();
    let (url, pem, srv) = tls_server(reply.clone());
    let (mut seat, mut b) = rig("hf-tls-ok");
    seat.write("w1", "http::Fetch:ok", "", json!({"cls": "Fetch", "props": {"url": format!("{url}/x"), "ca_pem": pem}}));
    wait(&mut seat, &mut b, "http::Fetch:ok", "finished", json!(true));
    assert_eq!(seat.cell("http::Fetch:ok", "status"), Some(json!("ok")), "{:?}", seat.cell("http::Fetch:ok", "head"));
    assert_eq!(seat.cell("http::Fetch:ok", "body"), Some(json!("hello")));
    srv.join().unwrap();
    // the same certificate without ca_pem is not trusted: an error that names the certificate
    let (url, _pem, srv) = tls_server(reply);
    seat.write("w2", "http::Fetch:no", "", json!({"cls": "Fetch", "props": {"url": url}}));
    wait(&mut seat, &mut b, "http::Fetch:no", "status", json!("error"));
    let why = seat.cell("http::Fetch:no", "error").unwrap().to_string();
    assert!(why.to_lowercase().contains("cert") || why.contains("UnknownIssuer"), "{why}");
    let _ = srv.join();
    // a bad ca_pem is refused by name
    seat.write("w3", "http::Fetch:bad", "", json!({"cls": "Fetch", "props": {"url": "https://127.0.0.1:1/", "ca_pem": "not pem"}}));
    wait(&mut seat, &mut b, "http::Fetch:bad", "status", json!("error"));
    assert!(seat.cell("http::Fetch:bad", "error").unwrap().to_string().contains("ca_pem"));
}

#[test]
fn a_secret_cut_across_two_pieces_of_a_stream_is_masked() {
    std::env::set_var("GL_HTTP_TEST_KEY2", "sk-0123456789abcdefXYZ");
    let body = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\nkey is sk-012345\r\nd\r\n6789abcdefXYZ\r\n0\r\n\r\n".to_vec();
    let (url, _srv) = server(vec![body]);
    let (mut seat, mut b) = rig("hf-cut");
    seat.write("w1", "http::Fetch:c", "", json!({"cls": "Fetch", "props": {"url": url, "stream": true, "keep": true, "bearer_env": "GL_HTTP_TEST_KEY2"}}));
    wait(&mut seat, &mut b, "http::Fetch:c", "finished", json!(true));
    let all = seat.cell("http::Fetch:c", "chunks").unwrap().as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect::<String>();
    assert_eq!(all, "key is ***");
    assert_eq!(seat.cell("http::Fetch:c", "body"), Some(json!("key is ***")));
}

#[test]
fn a_body_larger_than_the_old_cap_is_whole_and_a_request_has_no_time_limit_unless_it_names_one() {
    // 70 MiB (the engine's MAX_BODY was 64 MiB), straight through the client: the link's own capacity is not what is tested here
    let n = 70 * 1024 * 1024;
    let mut reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n").into_bytes();
    reply.extend(std::iter::repeat(b'a').take(n));
    let (url, _srv) = server(vec![reply]);
    let r = graphlink_http::client::request(&json!({"url": url}), &mut |_| {}).unwrap();
    assert_eq!(r.body.unwrap().len(), n);
    // a server that answers after 2 s, with no timeout_s: the request waits (the old default was 60 s, and a short timeout_s still cuts it)
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let h = std::thread::spawn(move || { let (mut s, _) = l.accept().unwrap(); let mut b = [0u8; 1024]; let _ = s.read(&mut b); std::thread::sleep(Duration::from_millis(1500)); let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"); });
    assert_eq!(graphlink_http::client::request(&json!({"url": url}), &mut |_| {}).unwrap().body.as_deref(), Some("ok"));
    h.join().unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let h = std::thread::spawn(move || { let (mut s, _) = l.accept().unwrap(); let mut b = [0u8; 1024]; let _ = s.read(&mut b); std::thread::sleep(Duration::from_millis(1500)); });
    assert!(graphlink_http::client::request(&json!({"url": url, "timeout_s": 0.3}), &mut |_| {}).is_err(), "timeout_s is the request's own opt-in");
    h.join().unwrap();
}

#[test]
fn a_short_secret_is_masked_too() {
    std::env::set_var("GL_HTTP_TEST_KEY3", "abc");
    let (url, _srv) = server(vec![b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nkey is abc"[..].to_vec()]);
    let r = graphlink_http::client::request(&json!({"url": url, "bearer_env": "GL_HTTP_TEST_KEY3"}), &mut |_| {}).unwrap();
    assert_eq!(r.body.as_deref(), Some("key is ***"));
}

/// The peer says what it is (#1143): `<ns>::About:main` has a one-line `doc` and a help `text` that names how a request is made and what is read on the Fetch.
#[test]
fn the_peer_writes_its_own_doc_and_help_on_its_about_entity() {
    let (seat, _b) = rig("http-about");
    let doc = seat.cell("http::About:main", "doc").expect("the peer publishes its doc");
    let text = seat.cell("http::About:main", "text").expect("and its help text");
    assert!(doc.as_str().map_or(false, |x| !x.is_empty() && x.len() < 200), "one short line: {doc}");
    let t = text.as_str().unwrap_or("");
    for want in ["http::Fetch:<name>", "url", "method", "finished", "http_status", "body", "chunks"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
}

const PAGE: &str = "<html><head><title>T</title><style>p{color:red}</style><script>var x=1;</script></head><body><h1>Title</h1><p>First <b>para</b>.</p><ul><li>one</li><li>two</li></ul><p><a href=\"/rel/page?q=1\">relative</a> and <a href=\"https://other.test/abs\">absolute</a> <a href=\"#top\">skip</a></p><pre><code>let a = 1;</code></pre></body></html>";
fn html_reply(body: &str) -> Vec<u8> { format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes() }
fn fetch_as(tag: &str, reply: Vec<u8>, extra: J) -> (FakeSeat, String) {
    let (url, _srv) = server(vec![reply]);
    let (mut seat, mut b) = rig(tag);
    let mut props = json!({"url": format!("{url}/doc/x")});
    if let J::Object(m) = extra { for (k, v) in m { props[k] = v; } }
    seat.write("w1", "http::Fetch:p", "", json!({"cls": "Fetch", "props": props}));
    wait(&mut seat, &mut b, "http::Fetch:p", "finished", json!(true));
    (seat, url)
}

#[test]
fn as_text_is_the_page_as_readable_text_and_links_are_absolute() {
    let (seat, url) = fetch_as("hf-as-text", html_reply(PAGE), json!({"as": "text"}));
    let body = seat.cell("http::Fetch:p", "body").unwrap(); let body = body.as_str().unwrap();
    assert!(body.contains("Title") && body.contains("First para.") && body.contains("one") && body.contains("two"), "{body}");
    assert!(!body.contains('<') && !body.contains("var x") && !body.contains("color:red"), "no tags, scripts or styles: {body}");
    assert!(body.lines().any(|l| l.contains("one")) && !body.lines().any(|l| l.contains("one") && l.contains("two")), "block structure is line breaks: {body}");
    assert_eq!(seat.cell("http::Fetch:p", "links"), Some(json!([{"text": "relative", "url": format!("{url}/rel/page?q=1")}, {"text": "absolute", "url": "https://other.test/abs"}])));
}

#[test]
fn as_markdown_is_the_page_as_markdown() {
    let (seat, _url) = fetch_as("hf-as-md", html_reply(PAGE), json!({"as": "markdown"}));
    let body = seat.cell("http::Fetch:p", "body").unwrap(); let body = body.as_str().unwrap().to_string();
    assert!(body.contains("# Title"), "{body}");
    assert!(body.contains("**para**") && body.lines().any(|l| l.starts_with('*') && l.ends_with("one")), "{body}");
    assert!(body.contains("[relative](/rel/page?q=1)"), "inline links keep the page's own href: {body}");
    assert!(body.contains("let a = 1;") && !body.contains("var x"), "{body}");
    assert_eq!(seat.cell("http::Fetch:p", "links").unwrap().as_array().unwrap().len(), 2);
}

#[test]
fn raw_is_the_default_and_leaves_the_body_alone_with_no_links() {
    for (tag, extra) in [("hf-raw-default", json!({})), ("hf-raw", json!({"as": "raw"}))] {
        let (seat, _) = fetch_as(tag, html_reply(PAGE), extra);
        assert_eq!(seat.cell("http::Fetch:p", "body"), Some(json!(PAGE)));
        assert_eq!(seat.cell("http::Fetch:p", "links"), None);
    }
}

#[test]
fn a_body_that_is_not_html_is_left_as_it_is_in_every_mode() {
    let json_body = "{\"a\": \"<b>x</b>\"}";
    let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json_body}", json_body.len()).into_bytes();
    for (tag, mode) in [("hf-json-t", "text"), ("hf-json-m", "markdown")] {
        let (seat, _) = fetch_as(tag, reply.clone(), json!({"as": mode}));
        assert_eq!(seat.cell("http::Fetch:p", "body"), Some(json!(json_body)));
        assert_eq!(seat.cell("http::Fetch:p", "links"), None);
    }
}

#[test]
fn an_unknown_as_is_an_error() {
    let (mut seat, mut b) = rig("hf-as-bad");
    seat.write("w1", "http::Fetch:p", "", json!({"cls": "Fetch", "props": {"url": "http://127.0.0.1:1/", "as": "pdf"}}));
    wait(&mut seat, &mut b, "http::Fetch:p", "status", json!("error"));
    assert!(seat.cell("http::Fetch:p", "error").unwrap().as_str().unwrap().contains("as must be"));
}

#[test]
fn redirects_are_not_followed_and_final_url_is_the_url_asked() {
    let reply = b"HTTP/1.1 302 Found\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    let (seat, url) = fetch_as("hf-redirect", reply, json!({}));
    assert_eq!(seat.cell("http::Fetch:p", "http_status"), Some(json!(302)));
    assert_eq!(seat.cell("http::Fetch:p", "headers").unwrap()["location"], json!("/elsewhere"));
    assert_eq!(seat.cell("http::Fetch:p", "final_url"), Some(json!(format!("{url}/doc/x"))));
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`: one write per prop, no `{cls, props}` create): the request is made once, when the writes are over.
#[test]
fn a_fetch_made_by_writing_its_props_one_by_one_makes_one_request_after_the_last_write() {
    let (url, srv) = server(vec![b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi".to_vec()]);
    let (mut seat, mut b) = rig("hf-props");
    seat.write("w1", "http::Fetch:pp", "url", json!(format!("{url}/x")));
    seat.write("w2", "http::Fetch:pp", "method", json!("post"));
    seat.write("w3", "http::Fetch:pp", "body", json!("ping"));
    wait(&mut seat, &mut b, "http::Fetch:pp", "finished", json!(true));
    for w in ["w1", "w2", "w3"] { assert!(!refused_w(&seat, w), "{w} was accepted"); }
    assert_eq!(seat.cell("http::Fetch:pp", "body"), Some(json!("hi")));
    let got = srv.join().unwrap().remove(0);
    assert!(got.starts_with("POST /x HTTP/1.1\r\n") && got.ends_with("ping"), "{got}");
    seat.write("w4", "http::Fetch:pp", "url", json!("http://x/"));   // the request is made: its props are not writable
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(refused_w(&seat, "w4"));
}

#[test]
fn a_fetch_written_without_a_url_is_made_as_an_error_not_silence() {
    let (mut seat, mut b) = rig("hf-nourl");
    seat.write("w1", "http::Fetch:nu", "method", json!("get"));
    wait(&mut seat, &mut b, "http::Fetch:nu", "status", json!("error"));
    assert_eq!(seat.cell("http::Fetch:nu", "finished"), Some(json!(true)));
}

fn refused_w(seat: &FakeSeat, w: &str) -> bool { seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == w)) }

/// The seat sends the writes of one setter run as ONE batch: one request, one receipt.
#[test]
fn a_fetch_sent_as_one_batch_makes_one_request_with_one_receipt() {
    let (url, srv) = server(vec![b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi".to_vec()]);
    let (mut seat, mut b) = rig("hf-batch");
    seat.write_batch("b1", &[("http::Fetch:bb", "url", json!(format!("{url}/x"))), ("http::Fetch:bb", "method", json!("post")), ("http::Fetch:bb", "body", json!("ping"))]);
    wait(&mut seat, &mut b, "http::Fetch:bb", "finished", json!(true));
    assert_eq!(seat.receipts("b1"), vec![None]);
    let got = srv.join().unwrap().remove(0);
    assert!(got.starts_with("POST /x HTTP/1.1\r\n") && got.ends_with("ping"), "{got}");
}

#[test]
fn a_query_sent_as_one_batch_and_a_refused_batch_make_nothing() {
    let (mut seat, mut b) = rig("hf-batch-refused");
    seat.write_batch("b1", &[("http::Fetch:nn", "url", json!("http://127.0.0.1:1/")), ("http::Nothing:x", "a", json!(1))]);
    for _ in 0..15 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let r = seat.receipts("b1");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    assert_eq!(seat.cell("http::Fetch:nn", "finished"), None, "no request was made");
    seat.write_batch("b2", &[("http::Query:q", "text", json!("rust")), ("http::Query:q", "count", json!(1))]);
    for _ in 0..5 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert_eq!(seat.receipts("b2").len(), 1, "a Query batch is answered once");
}
