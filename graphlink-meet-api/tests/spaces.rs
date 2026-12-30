//! Space: made by a create, ended by the `end` act; and the credentials: from the vault by name, a token in memory only.
mod common;
use common::*;
use graphlink_vault::{Memory, Store};
use serde_json::json;
use std::sync::{Arc, Mutex};

const SPACE: &str = r#"{"name":"spaces/abc123","meetingUri":"https://meet.google.com/abc-mnop-xyz","meetingCode":"abc-mnop-xyz","config":{"accessType":"TRUSTED"}}"#;

fn google() -> Fake {
    let n = Mutex::new(0u32);
    Fake::start(move |r| match (r.method.as_str(), r.path()) {
        ("POST", "/token") => token_reply(r, &n),
        ("POST", "/v2/spaces") => (200, SPACE.into()),
        ("POST", "/v2/spaces/abc123:endActiveConference") => (200, "{}".into()),
        _ => (404, r#"{"error":{"code":404,"message":"no such thing","status":"NOT_FOUND"}}"#.into()),
    })
}

#[test]
fn creating_a_space_makes_one_and_shows_its_links() {
    let g = google();
    let (mut seat, mut b) = rig("ma-space", &g, full_store());
    seat.write("w1", "meetapi::Space:a", "", json!({"cls": "Space", "props": {"access": "TRUSTED"}}));
    wait(&mut seat, &mut b, "meetapi::Space:a", "finished", json!(true));
    let c = |p: &str| seat.cell("meetapi::Space:a", p);
    assert_eq!((c("status"), c("error")), (Some(json!("ok")), None));
    assert_eq!(c("name"), Some(json!("spaces/abc123")));
    assert_eq!(c("meeting_uri"), Some(json!("https://meet.google.com/abc-mnop-xyz")));
    assert_eq!(c("meeting_code"), Some(json!("abc-mnop-xyz")));
    let api = g.api_requests();
    assert_eq!(api.len(), 1);
    assert_eq!((api[0].method.as_str(), api[0].path()), ("POST", "/v2/spaces"));
    assert_eq!(api[0].json(), json!({"config": {"accessType": "TRUSTED"}}));
    assert_eq!(api[0].bearer().as_deref(), Some("tok-1"));
    // the token exchange: the refresh-token grant with the three secrets, as a form
    let t = g.token_requests();
    assert_eq!(t.len(), 1);
    let form: Vec<(String, String)> = url::form_urlencoded::parse(t[0].body.as_bytes()).map(|(a, b)| (a.to_string(), b.to_string())).collect();
    for (k, v) in [("grant_type", "refresh_token"), ("client_id", CLIENT_ID), ("client_secret", CLIENT_SECRET), ("refresh_token", REFRESH)] {
        assert!(form.contains(&(k.into(), v.into())), "{k} missing: {form:?}");
    }
    // no credential and no token anywhere on the graph
    let all = everything(&seat);
    for s in [CLIENT_ID, CLIENT_SECRET, REFRESH, "tok-1"] { assert!(!all.contains(s), "{s} leaked"); }
}

#[test]
fn what_is_not_written_is_not_sent_and_props_may_come_one_by_one() {
    let g = google();
    let (mut seat, mut b) = rig("ma-bare", &g, full_store());
    seat.write("w1", "meetapi::Space:bare", "", json!({"cls": "Space", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Space:bare", "finished", json!(true));
    seat.write("w2", "meetapi::Space:drafted", "access", json!("RESTRICTED"));
    wait(&mut seat, &mut b, "meetapi::Space:drafted", "finished", json!(true));
    let api = g.api_requests();
    assert_eq!(api[0].json(), json!({}));
    assert_eq!(api[1].json(), json!({"config": {"accessType": "RESTRICTED"}}));
}

#[test]
fn the_end_act_ends_the_active_conference() {
    let g = google();
    let (mut seat, mut b) = rig("ma-end", &g, full_store());
    seat.write("w1", "meetapi::Space:a", "", json!({"cls": "Space", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Space:a", "finished", json!(true));
    seat.write("w2", "meetapi::Space:a", "end", json!(true));
    wait(&mut seat, &mut b, "meetapi::Space:a", "ended", json!(true));
    let api = g.api_requests();
    assert_eq!((api[1].method.as_str(), api[1].path()), ("POST", "/v2/spaces/abc123:endActiveConference"));
    assert_eq!(api[1].json(), json!({}));
}

#[test]
fn a_refused_end_says_why_and_a_result_prop_is_not_writable() {
    let n = Mutex::new(0u32);
    let g = Fake::start(move |r| match r.path() {
        "/token" => token_reply(r, &n),
        "/v2/spaces" => (200, SPACE.into()),
        _ => (403, r#"{"error":{"code":403,"message":"The caller does not have permission","status":"PERMISSION_DENIED"}}"#.into()),
    });
    let (mut seat, mut b) = rig("ma-endno", &g, full_store());
    seat.write("w1", "meetapi::Space:a", "", json!({"cls": "Space", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Space:a", "finished", json!(true));
    seat.write("w2", "meetapi::Space:a", "end", json!(true));
    wait(&mut seat, &mut b, "meetapi::Space:a", "ended", json!(false));
    let why = seat.cell("meetapi::Space:a", "error").unwrap().to_string();
    assert!(why.contains("403") && why.contains("PERMISSION_DENIED") && why.contains("does not have permission"), "{why}");
    seat.write("w3", "meetapi::Space:a", "name", json!("x"));
    for _ in 0..3 { b.tick(1.0).unwrap(); seat.pump(); }
    assert!(seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == "w3")), "a result prop is not writable");
}

#[test]
fn a_secret_that_is_missing_is_named_in_words_and_nothing_is_sent() {
    let g = google();
    let store = Arc::new(Memory::default());
    store.set("google-client-id", CLIENT_ID).unwrap(); store.set("google-refresh-token", REFRESH).unwrap();
    let (mut seat, mut b) = rig("ma-nosecret", &g, store);
    seat.write("w1", "meetapi::Space:a", "", json!({"cls": "Space", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Space:a", "status", json!("error"));
    assert_eq!(seat.cell("meetapi::Space:a", "finished"), Some(json!(true)));
    let why = seat.cell("meetapi::Space:a", "error").unwrap().to_string();
    assert!(why.contains("google-client-secret") && why.contains("vault::Secret:google-client-secret"), "{why}");
    for s in [CLIENT_ID, REFRESH] { assert!(!why.contains(s), "{why}"); }
    assert!(g.requests().is_empty(), "no request was made");
}

#[test]
fn the_token_is_kept_and_a_401_refreshes_it_once() {
    let n = Mutex::new(0u32);
    let g = Fake::start(move |r| match r.path() {
        "/token" => token_reply(r, &n),
        "/v2/spaces" if r.bearer().as_deref() == Some("tok-2") => (200, SPACE.into()),
        _ => (401, r#"{"error":{"code":401,"message":"expired","status":"UNAUTHENTICATED"}}"#.into()),
    });
    let (mut seat, mut b) = rig("ma-401", &g, full_store());
    seat.write("w1", "meetapi::Space:a", "", json!({"cls": "Space", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Space:a", "finished", json!(true));
    assert_eq!(seat.cell("meetapi::Space:a", "status"), Some(json!("ok")));
    let bearers: Vec<_> = g.api_requests().iter().map(|r| r.bearer().unwrap()).collect();
    assert_eq!(bearers, ["tok-1", "tok-2"], "one refused, one retried with a new token");
    // the token now held is used by the next call without asking again
    seat.write("w2", "meetapi::Space:b", "", json!({"cls": "Space", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Space:b", "finished", json!(true));
    assert_eq!(g.token_requests().len(), 2);
    assert_eq!(g.api_requests().last().unwrap().bearer().as_deref(), Some("tok-2"));
}

#[test]
fn a_refused_refresh_says_googles_reason_and_never_a_secret() {
    let g = Fake::start(|_| (400, format!(r#"{{"error":"invalid_grant","error_description":"Token has been expired or revoked.","echo":"{REFRESH}"}}"#)));
    let (mut seat, mut b) = rig("ma-revoked", &g, full_store());
    seat.write("w1", "meetapi::Space:a", "", json!({"cls": "Space", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Space:a", "status", json!("error"));
    let why = seat.cell("meetapi::Space:a", "error").unwrap().to_string();
    assert!(why.contains("invalid_grant") && why.contains("expired or revoked"), "{why}");
    let all = everything(&seat);
    for s in [CLIENT_ID, CLIENT_SECRET, REFRESH] { assert!(!all.contains(s), "{s} leaked"); }
}

#[test]
fn a_space_sent_as_one_batch_is_made_once_with_one_receipt_and_a_refused_batch_makes_none() {
    let g = google();
    let (mut seat, mut b) = rig("ma-batch", &g, full_store());
    seat.write_batch("b1", &[("meetapi::Space:one", "access", json!("RESTRICTED")), ("meetapi::Space:two", "access", json!("OPEN"))]);
    wait(&mut seat, &mut b, "meetapi::Space:one", "finished", json!(true));
    wait(&mut seat, &mut b, "meetapi::Space:two", "finished", json!(true));
    assert_eq!(seat.receipts("b1"), vec![None]);
    seat.write_batch("b2", &[("meetapi::Space:three", "access", json!("OPEN")), ("meetapi::Nothing:x", "a", json!(1))]);
    for _ in 0..10 { b.tick(1_000.0).unwrap(); seat.pump(); }
    let r = seat.receipts("b2");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    assert_eq!(seat.cell("meetapi::Space:three", "finished"), None, "not made");
    assert_eq!(g.api_requests().len(), 2);
}
