//! The Jira peer against a fake seat and a fake Jira (docs/jira.md).
//!
//! Every test first waits for `jira::About:main`, so a peer that serves nothing
//! fails on an assertion before anything is written to it.

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
#[path = "common/fake.rs"]
mod fake;

use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use common::FakeSeat;
use graphlink_jira::Opts;
use graphlink_vault::{Memory, Vault};
use serde_json::{json, Value};

const DEADLINE: Duration = Duration::from_secs(3);
const NAP: Duration = Duration::from_millis(10);
const ABOUT: &str = "jira::About:main";
const SECRET: &str = "jira::Secret:s";
const SITE: &str = "jira::Site:main";
const ISSUE: &str = "jira::Issue:ABC-1";
const SEARCH: &str = "jira::Search:mine";
const BASIC: &str = "Basic bWVAZXhhbXBsZS5jb206dGVzdGtleQ==";
/// base64(email:key), without the scheme
const B64: &str = "bWVAZXhhbXBsZS5jb206dGVzdGtleQ==";

// ---- helpers ----------------------------------------------------------------

fn start(tag: &str) -> FakeSeat {
    start_with(tag, |_| {})
}

fn start_with(tag: &str, tune: impl FnOnce(&mut Opts)) -> FakeSeat {
    let mut seat = FakeSeat::start(tag);
    let name = seat.name.clone();
    let mut opts = Opts {
        poll_ms: 200,
        max_watch: 2,
        max_results: 5,
        nap_ms: 10,
        timeout_ms: 1000,
    };
    tune(&mut opts);
    thread::spawn(move || {
        let vault = Vault::new(Arc::new(Memory::default()));
        let _ = graphlink_jira::serve(&name, common::NS, &common::NUMBERS, opts, vault);
    });
    wait(&mut seat, ABOUT, "doc", |v| v.is_string());
    seat
}

fn get(seat: &FakeSeat, id: &str, prop: &str) -> Option<Value> {
    common::cell(&seat.reader(), id, prop)
}

fn wait(seat: &mut FakeSeat, id: &str, prop: &str, ok: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + DEADLINE;
    loop {
        seat.pump();
        let now = get(seat, id, prop);
        if now.as_ref().is_some_and(&ok) || Instant::now() >= end {
            assert!(
                now.as_ref().is_some_and(&ok),
                "{id}.{prop} did not get there, last: {now:?}"
            );
            return now.unwrap_or(Value::Null);
        }
        thread::sleep(NAP);
    }
}

fn wait_eq(seat: &mut FakeSeat, id: &str, prop: &str, want: Value) {
    wait(seat, id, prop, |v| *v == want);
}

fn wait_has(seat: &mut FakeSeat, id: &str, prop: &str, part: &str) -> Value {
    wait(seat, id, prop, |v| v.to_string().contains(part))
}

fn wait_asked(seat: &mut FakeSeat, jira: &fake::Fake) {
    let end = Instant::now() + DEADLINE;
    while jira.requests().is_empty() {
        assert!(Instant::now() < end, "Jira was never asked");
        seat.pump();
        thread::sleep(NAP);
    }
}

/// The receipt of `wid`, as the debug text of the event that carries it.
fn receipt(seat: &mut FakeSeat, wid: &str) -> String {
    let quoted = format!("\"{wid}\"");
    let end = Instant::now() + DEADLINE;
    loop {
        seat.pump();
        let found = seat
            .events
            .iter()
            .map(|e| format!("{e:?}"))
            .find(|s| s.contains(&quoted));
        if found.is_some() || Instant::now() >= end {
            assert!(found.is_some(), "no receipt for {wid}");
            return found.unwrap_or_default();
        }
        thread::sleep(NAP);
    }
}

fn assert_clean(text: &str, what: &str) {
    assert!(!text.contains(fake::KEY), "{what} shows the key: {text}");
    assert!(
        !text.contains(B64),
        "{what} shows base64 of email:key: {text}"
    );
}

/// Every reading of About, Secret and Site, and everything the peer sent.
fn assert_all_clean(seat: &mut FakeSeat) {
    seat.pump();
    let rows: [(&str, &[&str]); 3] = [
        (ABOUT, &["doc", "text"]),
        (SECRET, &["value", "set", "set_at", "retire"]),
        (
            SITE,
            &[
                "site",
                "email",
                "key_from",
                "user",
                "state",
                "error",
                "observed_at",
                "retire",
            ],
        ),
    ];
    for (id, props) in rows {
        for prop in props {
            let shown = get(seat, id, prop).unwrap_or(Value::Null).to_string();
            assert_clean(&shown, &format!("{id}.{prop}"));
        }
    }
    assert_clean(&format!("{:?}", seat.events), "what the peer sent");
}

fn accept(seat: &mut FakeSeat, wid: &str, id: &str, prop: &str, value: Value) -> String {
    seat.write(wid, id, prop, value);
    let r = receipt(seat, wid);
    assert!(!r.contains("refused: Some"), "{id}.{prop} was refused: {r}");
    assert_clean(&r, "the receipt");
    r
}

fn refuse(seat: &mut FakeSeat, wid: &str, id: &str, prop: &str, value: Value) -> String {
    seat.write(wid, id, prop, value);
    let r = receipt(seat, wid);
    assert!(
        !r.contains("refused: None"),
        "{id}.{prop} was not refused: {r}"
    );
    assert_clean(&r, "the receipt");
    r
}

fn create(seat: &mut FakeSeat, wid: &str, id: &str, props: Value) {
    accept(seat, wid, id, "", json!({ "props": props }));
}

/// Deleting is the write `retire = true` (assumed from the docs' wording).
fn delete(seat: &mut FakeSeat, wid: &str, id: &str) {
    accept(seat, wid, id, "retire", json!(true));
}

/// The other form of delete: prop "" with value null.
fn delete_null(seat: &mut FakeSeat, wid: &str, id: &str) {
    accept(seat, wid, id, "", Value::Null);
}

fn site_props(url: &str) -> Value {
    json!({ "site": url, "email": fake::EMAIL, "key_from": SECRET })
}

fn connect(seat: &mut FakeSeat, jira: &fake::Fake) {
    create(seat, "c-secret", SECRET, json!({ "value": fake::KEY }));
    create(seat, "c-site", SITE, site_props(&jira.url));
    wait_eq(seat, SITE, "state", json!("ok"));
}

fn run_for(seat: &mut FakeSeat, time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        seat.pump();
        thread::sleep(NAP);
    }
}

/// Lets what is in flight finish, then asserts that Jira is left alone.
fn assert_quiet(seat: &mut FakeSeat, jira: &fake::Fake) {
    run_for(seat, Duration::from_millis(500));
    let before = jira.requests().len();
    run_for(seat, Duration::from_millis(700));
    assert_eq!(jira.requests().len(), before, "Jira is still being asked");
}

// ---- tests ------------------------------------------------------------------

#[test]
fn about_says_what_the_peer_is() {
    let mut seat = start("a");
    let doc = wait(&mut seat, ABOUT, "doc", |v| v.is_string());
    let doc = doc.as_str().unwrap_or_default();
    assert!(!doc.is_empty() && !doc.contains('\n'), "doc is one line");
    wait(&mut seat, ABOUT, "text", |v| {
        v.as_str().is_some_and(|s| !s.is_empty())
    });
}

#[test]
fn secret_is_write_only_and_can_be_forgotten() {
    let mut seat = start("b");
    let jira = fake::Fake::start();
    create(&mut seat, "w1", SECRET, json!({}));
    accept(&mut seat, "w2", SECRET, "value", json!("wrongkey"));
    wait_eq(&mut seat, SECRET, "set", json!(true));
    wait(&mut seat, SECRET, "set_at", |v| !v.is_null());
    assert!(get(&seat, SECRET, "value").map_or(true, |v| v.is_null()));

    create(&mut seat, "w3", SITE, site_props(&jira.url));
    wait_eq(&mut seat, SITE, "state", json!("error"));
    wait_has(&mut seat, SITE, "error", "not authenticated");

    accept(&mut seat, "w4", SECRET, "value", json!(fake::KEY));
    // Writing the site again has it checked with the new key at once.
    accept(&mut seat, "w5", SITE, "key_from", json!(SECRET));
    wait_eq(&mut seat, SITE, "state", json!("ok"));
    assert!(get(&seat, SECRET, "value").map_or(true, |v| v.is_null()));

    delete(&mut seat, "w6", SECRET);
    wait_eq(&mut seat, SITE, "state", json!("error"));
}

#[test]
fn site_checks_who_it_is() {
    let mut seat = start("c");
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    wait_eq(&mut seat, SITE, "user", json!("Test User"));
    wait_eq(&mut seat, SITE, "site", json!(jira.url));
    wait_eq(&mut seat, SITE, "email", json!(fake::EMAIL));
    wait_eq(&mut seat, SITE, "key_from", json!(SECRET));
    wait(&mut seat, SITE, "observed_at", |v| !v.is_null());

    let asked = jira.requests();
    assert!(asked
        .iter()
        .any(|r| r.method == "GET" && r.path == "/rest/api/2/myself"));
    for r in &asked {
        assert!(format!("{:?}", r.auth).contains(BASIC), "basic auth");
        assert!(!r.path.contains(fake::KEY), "the key is in a path");
        assert!(
            !r.body.to_string().contains(fake::KEY),
            "the key is in a body"
        );
    }
    for prop in ["site", "email", "key_from", "user", "state", "error"] {
        let shown = get(&seat, SITE, prop).unwrap_or(Value::Null).to_string();
        assert!(!shown.contains(fake::KEY), "{prop} shows the key");
    }
}

#[test]
fn site_refuses_what_cannot_work() {
    let mut seat = start("d");
    let jira = fake::Fake::start();
    create(&mut seat, "w0", SECRET, json!({ "value": fake::KEY }));

    let bad = [
        ("w1", site_props("ftp://example.com")),
        ("w2", json!({ "site": jira.url, "key_from": SECRET })),
        (
            "w3",
            json!({ "site": jira.url, "email": fake::EMAIL, "key_from": "jira::Secret:none" }),
        ),
    ];
    for (wid, props) in bad {
        refuse(&mut seat, wid, SITE, "", json!({ "props": props }));
    }
    assert!(jira.requests().is_empty(), "a refused site was asked");

    create(&mut seat, "w4", SITE, site_props(&jira.url));
    wait_eq(&mut seat, SITE, "state", json!("ok"));
    refuse(
        &mut seat,
        "w5",
        "jira::Site:other",
        "",
        json!({ "props": site_props(&jira.url) }),
    );
    refuse(
        &mut seat,
        "w6",
        SITE,
        "key_from",
        json!("jira::Secret:none"),
    );
    refuse(&mut seat, "w7", SITE, "site", json!("example.com"));
    wait_eq(&mut seat, SITE, "key_from", json!(SECRET));
    wait_eq(&mut seat, SITE, "site", json!(jira.url));

    accept(&mut seat, "w8", SITE, "email", json!("other@example.com"));
    wait_eq(&mut seat, SITE, "email", json!("other@example.com"));
    wait_eq(&mut seat, SITE, "state", json!("error"));
}

// ---- where the key is sent, and what is shown -------------------------------

#[test]
fn a_redirect_is_not_followed() {
    let mut seat = start("j");
    let other = fake::Fake::start();
    create(&mut seat, "w0", SECRET, json!({ "value": fake::KEY }));
    for (i, code) in [301, 302, 303, 307, 308].into_iter().enumerate() {
        let jira = fake::Fake::start();
        jira.set_mode(fake::Mode::Redirect(code, other.url.clone()));
        if i == 0 {
            create(&mut seat, "w1", SITE, site_props(&jira.url));
        } else {
            accept(
                &mut seat,
                &format!("s{code}"),
                SITE,
                "site",
                json!(jira.url),
            );
            accept(
                &mut seat,
                &format!("k{code}"),
                SITE,
                "key_from",
                json!(SECRET),
            );
        }
        wait_asked(&mut seat, &jira);
        run_for(&mut seat, Duration::from_millis(500));
        wait_eq(&mut seat, SITE, "state", json!("error"));
        assert!(
            other.requests().is_empty(),
            "a {code} redirect was followed: {:?}",
            other.requests()
        );
    }
}

#[test]
fn a_changed_site_needs_key_from_again() {
    let mut seat = start("k");
    let first = fake::Fake::start();
    let second = fake::Fake::start();
    connect(&mut seat, &first);

    accept(&mut seat, "w1", SITE, "site", json!(second.url));
    wait_eq(&mut seat, SITE, "site", json!(second.url));
    wait_eq(&mut seat, SITE, "state", json!("error"));
    wait_has(&mut seat, SITE, "error", "key_from");
    assert!(get(&seat, SITE, "key_from").map_or(true, |v| v.is_null() || v == json!("")));
    // neither a poll nor a changed key may send anything there
    accept(&mut seat, "w2", SECRET, "value", json!(fake::KEY));
    run_for(&mut seat, Duration::from_millis(700));
    assert!(
        second.requests().is_empty(),
        "the new address got a request"
    );

    accept(&mut seat, "w3", SITE, "key_from", json!(SECRET));
    wait_eq(&mut seat, SITE, "state", json!("ok"));
    assert!(second.requests().iter().any(|r| r.auth == BASIC));
}

#[test]
fn a_hanging_jira_times_out_and_blocks_nothing() {
    let mut seat = start_with("l", |o| o.timeout_ms = 2000);
    let jira = fake::Fake::start();
    jira.set_mode(fake::Mode::Hang);
    create(&mut seat, "w1", SECRET, json!({ "value": fake::KEY }));
    create(&mut seat, "w2", SITE, site_props(&jira.url));
    wait_asked(&mut seat, &jira);
    let asked = Instant::now();

    create(
        &mut seat,
        "w3",
        "jira::Secret:t",
        json!({ "value": "another" }),
    );
    wait_eq(&mut seat, "jira::Secret:t", "set", json!(true));
    assert!(
        asked.elapsed() < Duration::from_millis(1500),
        "the peer waited for Jira: {:?}",
        asked.elapsed()
    );
    assert_ne!(
        get(&seat, SITE, "state"),
        Some(json!("error")),
        "gave up early"
    );

    wait_eq(&mut seat, SITE, "state", json!("error"));
    wait(&mut seat, SITE, "error", |v| {
        v.as_str().is_some_and(|s| !s.is_empty())
    });
}

/// The peer logs from inside this process, so the scenarios run in a child
/// copy of the test binary, whose stderr can be read.
#[test]
fn the_key_never_shows() {
    const CHILD: &str = "GL_JIRA_ECHO_CHILD";
    if std::env::var_os(CHILD).is_some() {
        echoed_key_scenarios();
        return;
    }
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_key_never_shows",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "the child failed:\n{stdout}\n{stderr}"
    );
    assert_clean(&stderr, "stderr");
    assert_clean(&stdout, "stdout");
}

fn echoed_key_scenarios() {
    let mut seat = start("m");
    let jira = fake::Fake::start();
    jira.set_mode(fake::Mode::Echo(401));
    create(&mut seat, "w1", SECRET, json!({ "value": fake::KEY }));
    create(&mut seat, "w2", SITE, site_props(&jira.url));
    wait_eq(&mut seat, SITE, "state", json!("error"));
    assert_all_clean(&mut seat);

    for (i, status) in [400, 403, 500, 200].into_iter().enumerate() {
        jira.set_mode(fake::Mode::Echo(status));
        let before = jira.requests().len();
        accept(&mut seat, &format!("e{i}"), SITE, "key_from", json!(SECRET));
        run_for(&mut seat, Duration::from_millis(500));
        assert!(jira.requests().len() > before, "not asked for {status}");
        assert_all_clean(&mut seat);
    }
}

/// Needs Issue: fails until Issue is built.
#[test]
fn issue_receipts_hide_the_key() {
    let mut seat = start("n");
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    create(&mut seat, "w1", ISSUE, json!({}));
    wait_eq(&mut seat, ISSUE, "summary", json!("Fix the boat"));

    jira.set_mode(fake::Mode::Echo(400));
    refuse(&mut seat, "w2", ISSUE, "comment", json!("second"));
    refuse(&mut seat, "w3", ISSUE, "summary", json!("other"));
    run_for(&mut seat, Duration::from_millis(500));
    let shown = get(&seat, ISSUE, "error")
        .unwrap_or(Value::Null)
        .to_string();
    assert_clean(&shown, "the issue's error");
    assert_all_clean(&mut seat);
}

#[test]
fn a_secret_can_be_deleted_in_both_forms() {
    for (tag, null) in [("o", false), ("p", true)] {
        let mut seat = start(tag);
        let jira = fake::Fake::start();
        connect(&mut seat, &jira);
        if null {
            delete_null(&mut seat, "w1", SECRET);
        } else {
            delete(&mut seat, "w1", SECRET);
        }
        wait_eq(&mut seat, SITE, "state", json!("error"));
        assert_quiet(&mut seat, &jira);
    }
}

#[test]
fn a_site_can_be_deleted_in_both_forms() {
    for (tag, null) in [("q", false), ("r", true)] {
        let mut seat = start(tag);
        let jira = fake::Fake::start();
        connect(&mut seat, &jira);
        if null {
            delete_null(&mut seat, "w1", SITE);
        } else {
            delete(&mut seat, "w1", SITE);
        }
        assert_quiet(&mut seat, &jira);
        // only one Site may exist, so this works only if the first is gone
        create(&mut seat, "w2", "jira::Site:other", site_props(&jira.url));
        wait_eq(&mut seat, "jira::Site:other", "state", json!("ok"));
    }
}

#[test]
fn plain_http_and_user_at_host_are_refused() {
    let mut seat = start("s");
    let jira = fake::Fake::start();
    let host = jira.url.trim_start_matches("http://").to_string();
    create(&mut seat, "w0", SECRET, json!({ "value": fake::KEY }));

    let bad = [
        "http://example.invalid".to_string(),
        "http://127.0.0.1.example.com".to_string(),
        "http://localhost.example.invalid".to_string(),
        "http://127.0.0.2".to_string(),
        "http://0.0.0.0:1".to_string(),
        format!("http://user@{host}"),
        format!("http://user:pw@{host}"),
        "http://127.0.0.1:80@example.invalid".to_string(),
        "https://user@example.invalid".to_string(),
        "https://user:pw@example.invalid".to_string(),
    ];
    for (i, url) in bad.iter().enumerate() {
        refuse(
            &mut seat,
            &format!("n{i}"),
            SITE,
            "",
            json!({ "props": site_props(url) }),
        );
    }
    assert!(jira.requests().is_empty(), "a refused site was asked");

    create(&mut seat, "w1", SITE, site_props(&jira.url));
    wait_eq(&mut seat, SITE, "state", json!("ok"));
    for (i, url) in bad.iter().enumerate() {
        refuse(&mut seat, &format!("u{i}"), SITE, "site", json!(url));
    }
    wait_eq(&mut seat, SITE, "site", json!(jira.url));
    wait_eq(&mut seat, SITE, "key_from", json!(SECRET));
}

#[test]
fn plain_http_is_allowed_on_loopback() {
    let mut seat = start("t");
    let v4 = fake::Fake::start();
    connect(&mut seat, &v4);
    let v6 = fake::Fake::start_on("[::1]:0");
    let named = fake::Fake::start();
    let localhost = named.url.replace("127.0.0.1", "localhost");
    for (i, url) in [localhost, v6.url.clone()].into_iter().enumerate() {
        accept(&mut seat, &format!("s{i}"), SITE, "site", json!(url));
        wait_eq(&mut seat, SITE, "state", json!("error"));
        accept(&mut seat, &format!("k{i}"), SITE, "key_from", json!(SECRET));
        wait_eq(&mut seat, SITE, "state", json!("ok"));
    }
}

#[test]
fn the_site_follows_its_secret() {
    // no poll within the test, so only a recheck at once can pass
    let mut seat = start_with("u", |o| o.poll_ms = 60_000);
    let jira = fake::Fake::start();
    create(&mut seat, "w1", SECRET, json!({}));
    create(&mut seat, "w2", SITE, site_props(&jira.url));
    wait_eq(&mut seat, SITE, "state", json!("error"));
    run_for(&mut seat, Duration::from_millis(500));
    assert!(jira.requests().is_empty(), "Jira was asked without a key");

    accept(&mut seat, "w3", SECRET, "value", json!(fake::KEY));
    wait_eq(&mut seat, SITE, "state", json!("ok"));
    accept(&mut seat, "w4", SECRET, "value", json!("wrongkey"));
    wait_eq(&mut seat, SITE, "state", json!("error"));
    accept(&mut seat, "w5", SECRET, "value", json!(fake::KEY));
    wait_eq(&mut seat, SITE, "state", json!("ok"));
    delete(&mut seat, "w6", SECRET);
    wait_eq(&mut seat, SITE, "state", json!("error"));
}

// ---- Issue and Search -------------------------------------------------------

#[test]
fn issue_shows_what_jira_has() {
    let mut seat = start("e");
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    create(&mut seat, "w1", ISSUE, json!({}));
    wait_eq(&mut seat, ISSUE, "ready", json!(true));
    let want = [
        ("key", json!("ABC-1")),
        ("summary", json!("Fix the boat")),
        ("description", json!("the boat leaks")),
        ("status", json!("Open")),
        ("type", json!("Bug")),
        ("priority", json!("High")),
        ("assignee", json!("Ann Lee")),
        ("reporter", json!("Bo Kim")),
        ("labels", json!(["sea"])),
        ("created", json!("2026-12-01T10:00:00.000+0000")),
        ("updated", json!("2026-12-02T10:00:00.000+0000")),
        (
            "comments",
            json!([{
                "id": "9",
                "author": "Bo Kim",
                "created": "2026-12-01T11:00:00.000+0000",
                "body": "first"
            }]),
        ),
        ("url", json!(format!("{}/browse/ABC-1", jira.url))),
    ];
    for (prop, value) in want {
        wait_eq(&mut seat, ISSUE, prop, value);
    }
    wait(&mut seat, ISSUE, "observed_at", |v| !v.is_null());

    jira.change("ABC-1", "summary", json!("Sink the boat"));
    wait_eq(&mut seat, ISSUE, "summary", json!("Sink the boat"));
}

#[test]
fn issue_watches_are_checked_and_counted() {
    let mut seat = start("f");
    let jira = fake::Fake::start();
    create(&mut seat, "w1", ISSUE, json!({}));
    wait_has(&mut seat, ISSUE, "error", "no site");

    connect(&mut seat, &jira);
    wait_eq(&mut seat, ISSUE, "summary", json!("Fix the boat"));

    refuse(
        &mut seat,
        "w2",
        "jira::Issue:nonsense",
        "",
        json!({ "props": {} }),
    );
    create(&mut seat, "w3", "jira::Issue:ABC-404", json!({}));
    wait_has(&mut seat, "jira::Issue:ABC-404", "error", "no such issue");
    // max_watch is 2
    refuse(
        &mut seat,
        "w4",
        "jira::Issue:ABC-2",
        "",
        json!({ "props": {} }),
    );

    delete(&mut seat, "w5", ISSUE);
    delete(&mut seat, "w6", "jira::Issue:ABC-404");
    assert_quiet(&mut seat, &jira);
    assert!(jira.requests().iter().all(|r| r.method != "DELETE"));
}

#[test]
fn issue_writes_reach_jira() {
    let mut seat = start("g");
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    create(&mut seat, "w1", ISSUE, json!({}));
    wait_eq(&mut seat, ISSUE, "summary", json!("Fix the boat"));

    let fields = [
        ("w2", "summary", json!("Patch the boat")),
        ("w3", "description", json!("patched")),
        ("w4", "labels", json!(["sea", "wood"])),
    ];
    for (wid, prop, value) in fields {
        accept(&mut seat, wid, ISSUE, prop, value.clone());
        wait_eq(&mut seat, ISSUE, prop, value.clone());
        assert!(jira.requests().iter().any(|r| r.method == "PUT"
            && r.path.starts_with("/rest/api/2/issue/ABC-1")
            && r.body["fields"][prop] == value));
    }

    let listed = refuse(&mut seat, "w5", ISSUE, "status", json!("Nowhere"));
    assert!(listed.contains("In Progress"), "{listed}");
    assert!(listed.contains("Done"), "{listed}");
    accept(&mut seat, "w6", ISSUE, "status", json!("In Progress"));
    assert!(jira.requests().iter().any(|r| r.method == "POST"
        && r.path.starts_with("/rest/api/2/issue/ABC-1/transitions")
        && r.body["transition"]["id"].to_string().contains("11")));

    accept(&mut seat, "w7", ISSUE, "comment", json!("second"));
    assert!(jira.requests().iter().any(|r| r.method == "POST"
        && r.path.starts_with("/rest/api/2/issue/ABC-1/comment")
        && r.body["body"] == json!("second")));
    wait_has(&mut seat, ISSUE, "comments", "second");

    refuse(&mut seat, "w8", ISSUE, "created", json!("2000-01-01"));
    refuse(&mut seat, "w9", ISSUE, "reporter", json!("Me"));
}

#[test]
fn search_lists_keys() {
    let mut seat = start("h");
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    create(&mut seat, "w1", SEARCH, json!({ "jql": "project = ABC" }));
    wait_eq(&mut seat, SEARCH, "ready", json!(true));
    wait_eq(&mut seat, SEARCH, "keys", json!(["ABC-1"]));
    wait_eq(&mut seat, SEARCH, "more", json!(false));
    wait(&mut seat, SEARCH, "observed_at", |v| !v.is_null());
    assert!(jira.requests().iter().any(|r| r.method == "GET"
        && r.path.starts_with("/rest/api/2/search/jql")
        && r.path.contains("fields=key")
        && r.path.contains("maxResults=5")));

    accept(&mut seat, "w2", SEARCH, "jql", json!("project = ZZZ"));
    wait_eq(&mut seat, SEARCH, "keys", json!([]));

    delete(&mut seat, "w3", SEARCH);
    assert_quiet(&mut seat, &jira);
    assert!(jira.requests().iter().all(|r| r.method != "DELETE"));
}

#[test]
fn without_a_site_nothing_is_asked() {
    let mut seat = start("i");
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    create(&mut seat, "w1", ISSUE, json!({}));
    create(&mut seat, "w2", SEARCH, json!({ "jql": "project = ABC" }));
    wait_eq(&mut seat, ISSUE, "ready", json!(true));
    wait_eq(&mut seat, SEARCH, "ready", json!(true));

    delete(&mut seat, "w3", SITE);
    wait_has(&mut seat, ISSUE, "error", "no site");
    wait_has(&mut seat, SEARCH, "error", "no site");
    assert_quiet(&mut seat, &jira);
}

#[test]
fn a_hanging_write_blocks_nothing() {
    let mut seat = start_with("v", |o| o.timeout_ms = 2000);
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    create(&mut seat, "w1", ISSUE, json!({}));
    wait_eq(&mut seat, ISSUE, "summary", json!("Fix the boat"));
    jira.set_mode(fake::Mode::Hang);
    seat.write("w2", ISSUE, "summary", json!("other"));
    let t = Instant::now();
    create(
        &mut seat,
        "w3",
        "jira::Secret:other",
        json!({ "value": "another-key" }),
    );
    assert!(t.elapsed() < Duration::from_millis(1500));
    let r = receipt(&mut seat, "w2");
    assert!(!r.contains("refused: None"), "{r}");
}

#[test]
fn a_write_is_not_redirected() {
    let mut seat = start("w");
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    create(&mut seat, "w1", ISSUE, json!({}));
    wait_eq(&mut seat, ISSUE, "summary", json!("Fix the boat"));
    let other = fake::Fake::start();
    jira.set_mode(fake::Mode::Redirect(307, other.url.clone()));
    for (wid, prop, value) in [
        ("w2", "summary", "other"),
        ("w3", "comment", "second"),
        ("w4", "status", "Done"),
    ] {
        let r = refuse(&mut seat, wid, ISSUE, prop, json!(value));
        assert!(r.contains("307"), "{r}");
    }
    assert!(other.requests().is_empty());
}

#[test]
fn bad_issue_writes_are_not_sent() {
    let mut seat = start("x");
    let jira = fake::Fake::start();
    connect(&mut seat, &jira);
    create(&mut seat, "w1", ISSUE, json!({}));
    wait_eq(&mut seat, ISSUE, "summary", json!("Fix the boat"));
    for (wid, prop, value) in [
        ("b1", "summary", json!(5)),
        ("b2", "description", Value::Null),
        ("b3", "labels", json!("sea")),
        ("b4", "labels", json!([1])),
        ("b5", "status", json!("")),
        ("b6", "comment", json!("  ")),
        ("b7", "created", json!("x")),
        ("b8", "reporter", json!("Me")),
    ] {
        refuse(&mut seat, wid, ISSUE, prop, value);
    }
    assert!(jira
        .requests()
        .iter()
        .all(|r| r.method == "GET" && !r.path.contains("transitions")));
}
