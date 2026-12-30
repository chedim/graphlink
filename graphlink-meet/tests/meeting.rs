//! A Meeting against the fake meeting page (tests/common/fake.rs). Real Google Meet is not reached: what these tests prove is the peer, not Meet's DOM.
mod common;
use common::*;
use serde_json::json;

#[test]
fn it_joins_as_a_guest_with_the_microphone_and_the_camera_off() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("join", c);
    r.join("m");
    assert_eq!(r.fake.joined(), Some(("Memo".into(), false, false)), "name, microphone, camera");
    assert_eq!(r.cell("Meeting:m", "error"), Some(json!("")));
}

#[test]
fn it_waits_in_the_lobby_until_it_is_admitted() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("lobby", c);
    r.fake.lobby();
    let url = r.fake.url();
    r.create("Meeting:m", json!({"url": url, "name": "Memo"}));
    r.until_status("m", "waiting");
    for _ in 0..40 { r.tick(); std::thread::sleep(std::time::Duration::from_millis(25)); }
    assert_eq!(r.status("m").as_deref(), Some("waiting"), "no timeout of ours: still waiting");
    assert_eq!(r.fake.joined(), None);
    r.fake.admit();
    r.until_status("m", "joined");
    assert_eq!(r.fake.joined(), Some(("Memo".into(), false, false)));
}

#[test]
fn a_decline_is_an_error_in_words() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("decline", c);
    r.fake.lobby();
    let url = r.fake.url();
    r.create("Meeting:m", json!({"url": url, "name": "Memo"}));
    r.until_status("m", "waiting");
    r.fake.decline();
    r.until_status("m", "error");
    assert!(r.cell("Meeting:m", "error").unwrap().as_str().unwrap().contains("declined"));
}

#[test]
fn live_captions_are_lines_newest_last_and_a_growing_line_stays_one() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("captions", c);
    r.join("m");
    r.fake.caption("Ann", "hello");
    r.until("first caption", |r| r.cell("Meeting:m", "captions").and_then(|v| v.as_array().map(|a| a.len())) == Some(1));
    r.fake.caption("Ann", "hello there everyone");
    r.fake.caption("Bob", "hi Ann");
    r.until("both", |r| r.cell("Meeting:m", "captions").and_then(|v| v.as_array().map(|a| a.len())) == Some(2));
    let c = r.cell("Meeting:m", "captions").unwrap();
    assert_eq!((c[0]["speaker"].clone(), c[0]["text"].clone()), (json!("Ann"), json!("hello there everyone")));
    assert_eq!((c[1]["speaker"].clone(), c[1]["text"].clone()), (json!("Bob"), json!("hi Ann")));
    assert!(c[0]["at"].as_f64().unwrap() > 1e9, "at is a time: {}", c[0]["at"]);
    for _ in 0..10 { r.tick(); }
    assert_eq!(r.cell("Meeting:m", "captions").unwrap().as_array().unwrap().len(), 2, "the same blocks seen again add nothing");
}

#[test]
fn chat_messages_and_participants_are_read() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("chat", c);
    r.join("m");
    r.fake.people(&["Ann", "Bob", "Memo"]);
    r.fake.chat("Ann", "hi memo");
    r.until("the message and the people", |r| r.cell("Meeting:m", "messages").and_then(|v| v.as_array().map(|a| a.len())) == Some(1) && r.cell("Meeting:m", "participants") == Some(json!(["Ann", "Bob", "Memo"])));
    let m = r.cell("Meeting:m", "messages").unwrap();
    assert_eq!((m[0]["from"].clone(), m[0]["text"].clone()), (json!("Ann"), json!("hi memo")));
    assert!(m[0]["at"].as_f64().unwrap() > 1e9);
}

#[test]
fn say_posts_to_the_chat_and_is_refused_in_words_when_not_in_the_meeting() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("say", c);
    r.fake.lobby();
    let url = r.fake.url();
    r.create("Meeting:m", json!({"url": url, "name": "Memo"}));
    r.until_status("m", "waiting");
    let (ok, why) = r.act("m", "say", 1, json!({"text": "too early"}));
    assert!(!ok && why.contains("waiting"), "{why}");
    r.fake.admit();
    r.until_status("m", "joined");
    r.until("the chat is open", |r| { let _ = r; true });
    let (ok, why) = r.act("m", "say", 2, json!({"text": "hello, I am Memo"}));
    assert!(ok, "{why}");
    r.until("posted", |r| r.fake.chat_from("You") == vec!["hello, I am Memo".to_string()]);
    r.until("shown in messages", |r| r.cell("Meeting:m", "messages").and_then(|v| v.as_array().map(|a| a.len())) == Some(1));
    let (ok, why) = r.act("m", "say", 3, json!({}));
    assert!(!ok && why.contains("text"), "{why}");
    let (ok, why) = r.act("nope", "say", 1, json!({"text": "x"}));
    assert!(!ok && why.contains("nope"), "{why}");
}

#[test]
fn leave_leaves_and_the_meeting_is_ended() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("leave", c);
    r.join("m");
    let (ok, why) = r.act("m", "leave", 1, json!({}));
    assert!(ok, "{why}");
    r.until_status("m", "ended");
    r.until("the page was told", |r| r.fake.left());
}

#[test]
fn the_host_ending_the_meeting_is_ended() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("hostend", c);
    r.join("m");
    r.fake.end();
    r.until_status("m", "ended");
}

#[test]
fn a_sign_in_wall_is_an_error_that_says_so() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("wall", c);
    let url = r.fake.wall_url();
    r.create("Meeting:m", json!({"url": url}));
    r.until_status("m", "error");
    let e = r.cell("Meeting:m", "error").unwrap();
    assert!(e.as_str().unwrap().contains("sign-in wall"), "{e}");
}

#[test]
fn a_guest_without_a_name_is_told_to_give_one() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("noname", c);
    let url = r.fake.url();
    r.create("Meeting:m", json!({"url": url}));
    r.until_status("m", "error");
    assert!(r.cell("Meeting:m", "error").unwrap().as_str().unwrap().contains("name"));
    assert_eq!(r.fake.joined(), None);
}

#[test]
fn a_meeting_written_prop_by_prop_is_joined_once_after_the_last_write() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("draft", c);
    let url = r.fake.url();
    let w1 = r.put("Meeting:m", "url", json!(url));
    let w2 = r.put("Meeting:m", "name", json!("Memo"));
    r.until_status("m", "joined");
    assert!(!r.refused(&w1) && !r.refused(&w2));
    let w3 = r.put("Meeting:m", "url", json!("https://meet.google.com/aaa-bbbb-ccc"));
    for _ in 0..5 { r.tick(); }
    assert!(r.refused(&w3), "joined once: a later write is refused");
    // an act written prop by prop too
    r.put("Meeting:m:say:1", "text", json!("by props"));
    r.until("posted", |r| r.fake.chat_from("You") == vec!["by props".to_string()]);
}

#[test]
fn a_url_that_is_not_a_meet_link_is_refused_at_a_create_and_an_error_when_written_by_props() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("badurl", c);
    r.create("Meeting:a", json!({"url": "https://example.com/abc-defg-hij"}));
    for _ in 0..5 { r.tick(); }
    assert!(r.status("a").is_none(), "refused: no entity");
    r.put("Meeting:b", "url", json!("https://example.com/x"));
    r.until_status("b", "error");
    assert!(r.cell("Meeting:b", "error").unwrap().as_str().unwrap().contains("not a Meet link"));
    assert_eq!(r.b.tabs(), 0, "no browser was needed");
}

#[test]
fn keep_cuts_the_lists_to_the_last_lines() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::with("keep", c, |c| c.keep = Some(2));
    r.join("m");
    for i in 0..4 { r.fake.chat("Ann", &format!("m{i}")); }
    r.until("the last two", |r| r.cell("Meeting:m", "messages").map(|v| v.as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_string()).collect::<Vec<_>>()) == Some(vec!["m2".to_string(), "m3".to_string()]));
}

#[test]
fn deleting_the_meeting_closes_its_tab_and_stopping_closes_the_browser() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("stop", c);
    r.join("m");
    assert_eq!(r.b.tabs(), 1);
    r.delete("Meeting:m");
    r.until("the tab is closed", |r| r.b.tabs() == 0);
    r.join("n");
    assert_eq!(r.b.tabs(), 1);
    r.b.shutdown();
    assert_eq!(r.b.tabs(), 0);
}

#[test]
fn about_says_how_to_use_it() {
    let Some(c) = chrome() else { return };
    let r = Rig::new("about", c);
    let t = r.cell("About:main", "text").unwrap();
    assert!(t.as_str().unwrap().contains("meet::Meeting:<key>"));
}

fn profile_dir(tag: &str) -> String {
    let d = std::env::temp_dir().join(format!("graphlink-meet-test-{tag}-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    d.to_string_lossy().into_owned()
}

#[test]
fn create_makes_a_new_meeting_joins_it_and_publishes_its_address() {
    let Some(c) = chrome() else { return };
    let dir = profile_dir("create");
    let mut r = Rig::with("create", c, |c| c.profile = Some(dir.clone()));
    r.create("Meeting:m", json!({"create": true, "name": "Memo"}));
    r.until_status("m", "joined");
    assert_eq!(r.fake.new_hits(), 1, "/new was opened once");
    assert_eq!(r.cell("Meeting:m", "url"), Some(json!(r.fake.made_url())));
    assert_eq!(r.cell("Meeting:m", "code"), Some(json!("mak-emee-tin")));
    assert_eq!(r.fake.joined(), Some(("Memo".into(), false, false)), "microphone and camera off");
    r.fake.caption("Ann", "welcome");
    r.until("captions", |r| r.cell("Meeting:m", "captions").and_then(|v| v.as_array().map(|a| a.len())) == Some(1));
    let (ok, why) = r.act("m", "say", 1, json!({"text": "I made this meeting"}));
    assert!(ok, "{why}");
    r.until("posted", |r| r.fake.chat_from("You") == vec!["I made this meeting".to_string()]);
    let (ok, _) = r.act("m", "leave", 1, json!({}));
    assert!(ok);
    r.until_status("m", "ended");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn create_without_a_signed_in_profile_is_an_error_in_words_and_opens_nothing() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("createguest", c);
    r.create("Meeting:m", json!({"create": true, "name": "Memo"}));
    r.until_status("m", "error");
    assert!(r.cell("Meeting:m", "error").unwrap().as_str().unwrap().contains("signed-in profile"));
    assert_eq!((r.fake.new_hits(), r.b.tabs()), (0, 0));
}

#[test]
fn create_together_with_a_url_is_refused_in_words() {
    let Some(c) = chrome() else { return };
    let dir = profile_dir("both");
    let mut r = Rig::with("createurl", c, |c| c.profile = Some(dir.clone()));
    let url = r.fake.url();
    r.create("Meeting:a", json!({"create": true, "url": url}));
    for _ in 0..5 { r.tick(); }
    assert!(r.status("a").is_none(), "refused: no entity");
    r.put("Meeting:b", "create", json!(true));
    r.put("Meeting:b", "url", json!(url));
    r.until_status("b", "error");
    assert!(r.cell("Meeting:b", "error").unwrap().as_str().unwrap().contains("not both"));
    assert_eq!((r.fake.new_hits(), r.b.tabs()), (0, 0));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_created_meeting_written_prop_by_prop_is_made_once_after_the_last_write() {
    let Some(c) = chrome() else { return };
    let dir = profile_dir("createdraft");
    let mut r = Rig::with("createdraft", c, |c| c.profile = Some(dir.clone()));
    r.put("Meeting:m", "create", json!(true));
    r.put("Meeting:m", "name", json!("Memo"));
    r.until_status("m", "joined");
    assert_eq!(r.fake.new_hits(), 1);
    assert_eq!(r.cell("Meeting:m", "code"), Some(json!("mak-emee-tin")));
    let _ = std::fs::remove_dir_all(dir);
}

// ---- the microphone (--mic-source, --speaker-sink)

fn muted(r: &Rig, key: &str) -> Option<bool> { r.cell(&format!("Meeting:{key}"), "muted").and_then(|v| v.as_bool()) }

#[test]
fn the_microphone_is_unmuted_and_muted_by_acts_and_muted_is_the_pages_truth() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::with("mic", c, |c| c.mic_source = Some("memo_mic".into()));
    r.join("m");
    assert_eq!(r.fake.joined(), Some(("Memo".into(), false, false)), "joining is muted");
    r.until("muted is published", |r| muted(r, "m") == Some(true));
    assert_eq!(r.act("m", "unmute", 1, json!({})), (true, "ok".into()));
    assert!(r.fake.mic(), "the page's microphone is on");
    r.until("muted false", |r| muted(r, "m") == Some(false));
    for _ in 0..20 { r.tick(); std::thread::sleep(std::time::Duration::from_millis(25)); }
    assert!(r.fake.mic() && muted(&r, "m") == Some(false), "the peer does not turn a call's microphone off by itself");
    let clicks = r.fake.mic_clicks();
    assert_eq!(r.act("m", "unmute", 2, json!({})), (true, "ok".into()));
    assert_eq!(r.fake.mic_clicks(), clicks, "already on: nothing clicked");
    assert_eq!(r.act("m", "mute", 3, json!({})), (true, "ok".into()));
    assert!(!r.fake.mic());
    r.until("muted true again", |r| muted(r, "m") == Some(true));
    assert_eq!(r.fake.joined().map(|j| j.2), Some(false), "the camera was never on");
}

#[test]
fn the_microphone_acts_are_refused_in_words_without_a_microphone_or_before_joining() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("nomic", c);
    r.join("m");
    let (ok, why) = r.act("m", "unmute", 1, json!({}));
    assert!(!ok && why.contains("no microphone is configured for this peer"), "{why}");
    let (ok, why) = r.act("m", "mute", 2, json!({}));
    assert!(!ok && why.contains("no microphone is configured"), "{why}");
    assert!(!r.fake.mic(), "the microphone stays off");
    assert_eq!(r.fake.mic_clicks(), 0);
    let (ok, why) = r.act("nope", "unmute", 3, json!({}));
    assert!(!ok && why.contains("there is no meeting nope"), "{why}");

    let Some(c) = chrome() else { return };
    let mut r = Rig::with("mic-lobby", c, |c| c.mic_source = Some("memo_mic".into()));
    r.fake.lobby();
    let url = r.fake.url();
    r.create("Meeting:m", json!({"url": url, "name": "Memo"}));
    r.until_status("m", "waiting");
    let (ok, why) = r.act("m", "unmute", 1, json!({}));
    assert!(!ok && why.contains("not in the meeting"), "{why}");
    assert_eq!(r.fake.mic_clicks(), 0);
}

/// The fake page cannot see Chrome's environment: a script stands in for the Chrome binary, writes what it was started with, then runs the real one.
fn spy(tag: &str, real: &str) -> (String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("gl-meet-spy-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (script, out) = (dir.join("chrome.sh"), dir.join("seen.txt"));
    std::fs::write(&script, format!("#!/bin/sh\n{{ echo \"SOURCE=$PULSE_SOURCE\"; echo \"SINK=$PULSE_SINK\"; for a in \"$@\"; do echo \"ARG $a\"; done; }} > '{}'\nexec '{real}' \"$@\"\n", out.display())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script.display().to_string(), out)
}

#[test]
fn chrome_gets_the_two_devices_in_its_own_environment_and_the_permission_flag() {
    let Some(c) = chrome() else { return };
    let (script, seen) = spy("on", &c);
    let mut r = Rig::with("env", script, |c| { c.mic_source = Some("memo_mic.source".into()); c.speaker_sink = Some("meet_out".into()); });
    r.join("m");
    let got = std::fs::read_to_string(&seen).unwrap();
    assert!(got.contains("SOURCE=memo_mic.source\n") && got.contains("SINK=meet_out\n"), "{got}");
    assert!(got.lines().any(|l| l == "ARG --use-fake-ui-for-media-stream"), "{got}");
    assert!(std::env::var("PULSE_SOURCE").is_err() && std::env::var("PULSE_SINK").is_err(), "the peer's own environment is not changed");
}

#[test]
fn without_the_options_chrome_is_started_as_before() {
    let Some(c) = chrome() else { return };
    let (script, seen) = spy("off", &c);
    let mut r = Rig::new("noenv", script);
    r.join("m");
    let got = std::fs::read_to_string(&seen).unwrap();
    assert!(got.contains("SOURCE=\n") && got.contains("SINK=\n"), "{got}");
    assert!(!got.contains("use-fake-ui-for-media-stream"), "{got}");
}

#[test]
fn a_meeting_sent_as_one_batch_is_joined_once_with_one_receipt() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("batch", c);
    let url = r.fake.url();
    r.seat.write_batch("b1", &[(&format!("{NS}::Meeting:m"), "url", json!(url)), (&format!("{NS}::Meeting:m"), "name", json!("Memo"))]);
    r.until_status("m", "joined");
    assert_eq!(r.seat.receipts("b1"), vec![None]);
    r.seat.write_batch("b2", &[(&format!("{NS}::Meeting:z"), "url", json!(url)), (&format!("{NS}::Nothing:x"), "a", json!(1))]);
    for _ in 0..8 { r.tick(); }
    let rc = r.seat.receipts("b2");
    assert!(rc.len() == 1 && rc[0].is_some(), "one receipt, refused: {rc:?}");
    assert!(r.status("z").is_none(), "the meeting the refused batch began is not joined");
}
