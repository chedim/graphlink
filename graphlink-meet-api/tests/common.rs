//! The seat and the fake Google as the tests play them: the shared v2 fake seat with this peer's namespace, and a local server that stands for both the token endpoint and the Meet API. No real network, no real credential.
#![allow(dead_code)]
use graphlink_meet_api::bridge::Bridge;
use graphlink_meet_api::google::Endpoints;
use graphlink_vault::{Memory, Store};
use serde_json::Value as J;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const NS: &str = "meetapi";
pub const CLIENT_ID: &str = "fake-client-id-123";
pub const CLIENT_SECRET: &str = "fake-client-secret-456";
pub const REFRESH: &str = "fake-refresh-token-789";

pub struct FakeSeat(pub graphlink_shm::testing::FakeSeat);
impl std::ops::Deref for FakeSeat { type Target = graphlink_shm::testing::FakeSeat; fn deref(&self) -> &Self::Target { &self.0 } }
impl std::ops::DerefMut for FakeSeat { fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 } }

#[derive(Clone, Debug)]
pub struct Req { pub method: String, pub target: String, pub head: String, pub body: String }
impl Req {
    pub fn path(&self) -> &str { self.target.split('?').next().unwrap() }
    /// the decoded value of a query parameter
    pub fn query(&self, k: &str) -> Option<String> {
        let q = self.target.split_once('?')?.1;
        url::form_urlencoded::parse(q.as_bytes()).find(|(n, _)| n == k).map(|(_, v)| v.to_string())
    }
    pub fn json(&self) -> J { serde_json::from_str(&self.body).unwrap() }
    pub fn bearer(&self) -> Option<String> { self.head.lines().find_map(|l| l.strip_prefix("Authorization: Bearer ")).map(String::from) }
}

/// A server for both endpoints (`/token` and `/v2/...`); `route` answers (status, body). Every request is kept.
pub struct Fake { pub url: String, pub seen: Arc<Mutex<Vec<Req>>> }
impl Fake {
    pub fn start(route: impl Fn(&Req) -> (u16, String) + Send + 'static) -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<Req>>> = Arc::default();
        let log = seen.clone();
        std::thread::spawn(move || loop {
            let Ok((mut s, _)) = l.accept() else { return };
            let mut got = Vec::new(); let mut buf = [0u8; 4096];
            let (head, body) = loop {
                let n = s.read(&mut buf).unwrap_or(0); got.extend_from_slice(&buf[..n]);
                let t = String::from_utf8_lossy(&got).to_string();
                if let Some(i) = t.find("\r\n\r\n") {
                    let want = t[..i].lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                    if got.len() >= i + 4 + want || n == 0 { break (t[..i].to_string(), t[i + 4..].to_string()); }
                }
                if n == 0 { break (t, String::new()); }
            };
            let first = head.lines().next().unwrap_or("").to_string();
            let mut it = first.split_whitespace();
            let req = Req { method: it.next().unwrap_or("").into(), target: it.next().unwrap_or("").into(), head, body };
            log.lock().unwrap().push(req.clone());
            let (status, body) = route(&req);
            let _ = s.write_all(format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        });
        Fake { url, seen }
    }
    pub fn endpoints(&self) -> Endpoints { Endpoints { api: format!("{}/v2", self.url), token: format!("{}/token", self.url) } }
    pub fn requests(&self) -> Vec<Req> { self.seen.lock().unwrap().clone() }
    pub fn api_requests(&self) -> Vec<Req> { self.requests().into_iter().filter(|r| r.path().starts_with("/v2/")).collect() }
    pub fn token_requests(&self) -> Vec<Req> { self.requests().into_iter().filter(|r| r.path() == "/token").collect() }
}

/// the token endpoint of the fake: hands out `tok-1`, `tok-2`, ... (a counter in `n`)
pub fn token_reply(req: &Req, n: &Mutex<u32>) -> (u16, String) {
    let _ = req;
    let mut n = n.lock().unwrap(); *n += 1;
    (200, format!(r#"{{"access_token":"tok-{n}","expires_in":3599,"token_type":"Bearer"}}"#))
}

pub fn full_store() -> Arc<Memory> {
    let s = Arc::new(Memory::default());
    s.set("google-client-id", CLIENT_ID).unwrap(); s.set("google-client-secret", CLIENT_SECRET).unwrap(); s.set("google-refresh-token", REFRESH).unwrap();
    s
}

pub fn rig(tag: &str, fake: &Fake, store: Arc<dyn Store>) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat(graphlink_shm::testing::FakeSeat::start("sb", tag));
    let peer = seat.0.peer(NS);
    let mut b = Bridge::with(peer, NS, store, fake.endpoints());
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b)
}

pub fn wait(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str, want: J) {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if seat.cell(eid, prop) == Some(want.clone()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never became {want:?}: {:?}", seat.cell(eid, prop));
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// every value on the seat's side, as one text: for "no secret anywhere"
pub fn everything(seat: &FakeSeat) -> String { seat.scan("").iter().map(|(a, b, c)| format!("{a} {b} {c}")).collect::<Vec<_>>().join("\n") }
