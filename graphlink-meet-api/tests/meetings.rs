//! Search, Conference and Transcript: what a finished meeting left, read from the API's list calls to their last page.
mod common;
use common::*;
use serde_json::json;
use std::sync::Mutex;

fn google() -> Fake {
    let n = Mutex::new(0u32);
    Fake::start(move |r| match (r.method.as_str(), r.path()) {
        ("POST", "/token") => token_reply(r, &n),
        ("GET", "/v2/conferenceRecords") => match (r.query("pageToken").as_deref(), r.query("filter").as_deref()) {
            (None, Some(f)) if f == r#"space.meeting_code = "abc-mnop-xyz""# || f == r#"space.name = "spaces/abc123""# => (200, r#"{"conferenceRecords":[{"name":"conferenceRecords/c2"}],"nextPageToken":"p2"}"#.into()),
            (Some("p2"), _) => (200, r#"{"conferenceRecords":[{"name":"conferenceRecords/c1"}]}"#.into()),
            _ => (200, "{}".into()),
        },
        ("GET", "/v2/conferenceRecords/c1") => (200, r#"{"name":"conferenceRecords/c1","startTime":"2026-12-30T10:00:00Z","endTime":"2026-12-30T10:30:00Z","space":"spaces/abc123"}"#.into()),
        ("GET", "/v2/conferenceRecords/live") => (200, r#"{"name":"conferenceRecords/live","startTime":"2026-12-30T11:00:00Z","space":"spaces/abc123"}"#.into()),
        ("GET", "/v2/conferenceRecords/c1/participants") => (200, r#"{"participants":[
            {"name":"conferenceRecords/c1/participants/p1","earliestStartTime":"2026-12-30T10:00:00Z","latestEndTime":"2026-12-30T10:30:00Z","signedinUser":{"user":"users/1","displayName":"Ann"}},
            {"name":"conferenceRecords/c1/participants/p2","earliestStartTime":"2026-12-30T10:01:00Z","anonymousUser":{"displayName":"Guest"}}]}"#.into()),
        ("GET", "/v2/conferenceRecords/c1/transcripts") => (200, r#"{"transcripts":[{"name":"conferenceRecords/c1/transcripts/t1","state":"FILE_GENERATED","docsDestination":{"document":"d1","exportUri":"https://docs.google.com/document/d/d1/edit"}}]}"#.into()),
        ("GET", "/v2/conferenceRecords/c1/recordings") => (200, r#"{"recordings":[{"name":"conferenceRecords/c1/recordings/r1","state":"ENDED"},{"name":"conferenceRecords/c1/recordings/r2","state":"FILE_GENERATED","driveDestination":{"file":"f2","exportUri":"https://drive.google.com/file/d/f2/view"}}]}"#.into()),
        ("GET", p) if p.ends_with("/live/participants") || p.ends_with("/live/transcripts") || p.ends_with("/live/recordings") => (200, "{}".into()),
        ("GET", "/v2/conferenceRecords/c1/transcripts/t1/entries") => match r.query("pageToken").as_deref() {
            None => (200, r#"{"transcriptEntries":[{"name":"e1","participant":"conferenceRecords/c1/participants/p1","text":"hello","startTime":"2026-12-30T10:00:05Z"}],"nextPageToken":"n2"}"#.into()),
            _ => (200, r#"{"transcriptEntries":[{"name":"e2","participant":"conferenceRecords/c1/participants/p9","text":"bye","startTime":"2026-12-30T10:29:00Z"}]}"#.into()),
        },
        _ => (404, r#"{"error":{"code":404,"message":"no such thing","status":"NOT_FOUND"}}"#.into()),
    })
}

#[test]
fn a_search_by_meeting_code_lists_the_conference_ids_over_every_page() {
    let g = google();
    let (mut seat, mut b) = rig("mm-code", &g, full_store());
    seat.write("w1", "meetapi::Search:a", "", json!({"cls": "Search", "props": {"space": "abc-mnop-xyz"}}));
    wait(&mut seat, &mut b, "meetapi::Search:a", "finished", json!(true));
    assert_eq!(seat.cell("meetapi::Search:a", "status"), Some(json!("ok")));
    assert_eq!(seat.cell("meetapi::Search:a", "conferences"), Some(json!(["c2", "c1"])));
    assert_eq!(g.api_requests().len(), 2);
}

#[test]
fn a_search_by_resource_name_or_url_filters_the_same_way() {
    let g = google();
    let (mut seat, mut b) = rig("mm-name", &g, full_store());
    seat.write("w1", "meetapi::Search:n", "", json!({"cls": "Search", "props": {"space": "spaces/abc123"}}));
    wait(&mut seat, &mut b, "meetapi::Search:n", "finished", json!(true));
    seat.write("w2", "meetapi::Search:u", "", json!({"cls": "Search", "props": {"space": "https://meet.google.com/abc-mnop-xyz"}}));
    wait(&mut seat, &mut b, "meetapi::Search:u", "finished", json!(true));
    assert_eq!(seat.cell("meetapi::Search:n", "conferences"), Some(json!(["c2", "c1"])));
    assert_eq!(seat.cell("meetapi::Search:u", "conferences"), Some(json!(["c2", "c1"])));
}

#[test]
fn a_search_without_a_space_is_refused_in_words_and_sends_nothing() {
    let g = google();
    let (mut seat, mut b) = rig("mm-nospace", &g, full_store());
    seat.write("w1", "meetapi::Search:x", "", json!({"cls": "Search", "props": {}}));
    for _ in 0..3 { b.tick(1.0).unwrap(); seat.pump(); }
    let why = seat.events.iter().find_map(|e| match e { graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(w) }) if wid == "w1" => Some(format!("{w:?}")), _ => None }).expect("refused");
    assert!(why.contains("space"), "{why}");
    assert!(g.requests().is_empty());
}

#[test]
fn a_conference_shows_its_times_participants_transcripts_and_recordings() {
    let g = google();
    let (mut seat, mut b) = rig("mm-conf", &g, full_store());
    seat.write("w1", "meetapi::Conference:c1", "", json!({"cls": "Conference", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Conference:c1", "finished", json!(true));
    let c = |p: &str| seat.cell("meetapi::Conference:c1", p);
    assert_eq!(c("status"), Some(json!("ok")), "{:?}", c("error"));
    assert_eq!(c("start"), Some(json!("2026-12-30T10:00:00Z")));
    assert_eq!(c("end"), Some(json!("2026-12-30T10:30:00Z")));
    assert_eq!(c("space"), Some(json!("spaces/abc123")));
    assert_eq!(c("participants"), Some(json!([
        {"name": "Ann", "start": "2026-12-30T10:00:00Z", "end": "2026-12-30T10:30:00Z"},
        {"name": "Guest", "start": "2026-12-30T10:01:00Z"}])));
    assert_eq!(c("transcripts"), Some(json!([{"id": "c1/t1", "state": "FILE_GENERATED", "docs_uri": "https://docs.google.com/document/d/d1/edit"}])));
    assert_eq!(c("recordings"), Some(json!([{"id": "c1/r1", "state": "ENDED"}, {"id": "c1/r2", "state": "FILE_GENERATED", "drive_uri": "https://drive.google.com/file/d/f2/view"}])));
}

#[test]
fn a_conference_still_running_has_no_end_and_the_prefixed_id_is_accepted() {
    let g = google();
    let (mut seat, mut b) = rig("mm-live", &g, full_store());
    seat.write("w1", "meetapi::Conference:conferenceRecords/live", "", json!({"cls": "Conference", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Conference:conferenceRecords/live", "finished", json!(true));
    assert_eq!(seat.cell("meetapi::Conference:conferenceRecords/live", "end"), None);
    assert_eq!(seat.cell("meetapi::Conference:conferenceRecords/live", "participants"), Some(json!([])));
}

#[test]
fn a_transcript_reads_its_entries_over_every_page_with_display_names() {
    let g = google();
    let (mut seat, mut b) = rig("mm-tr", &g, full_store());
    seat.write("w1", "meetapi::Transcript:c1/t1", "", json!({"cls": "Transcript", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Transcript:c1/t1", "finished", json!(true));
    assert_eq!(seat.cell("meetapi::Transcript:c1/t1", "status"), Some(json!("ok")), "{:?}", seat.cell("meetapi::Transcript:c1/t1", "error"));
    assert_eq!(seat.cell("meetapi::Transcript:c1/t1", "entries"), Some(json!([
        {"participant": "Ann", "text": "hello", "start": "2026-12-30T10:00:05Z"},
        {"participant": "conferenceRecords/c1/participants/p9", "text": "bye", "start": "2026-12-30T10:29:00Z"}])));
}

#[test]
fn a_refusal_of_the_api_is_the_error_in_googles_words() {
    let g = google();
    let (mut seat, mut b) = rig("mm-404", &g, full_store());
    seat.write("w1", "meetapi::Conference:nope", "", json!({"cls": "Conference", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Conference:nope", "status", json!("error"));
    let why = seat.cell("meetapi::Conference:nope", "error").unwrap().to_string();
    assert!(why.contains("404") && why.contains("NOT_FOUND") && why.contains("no such thing"), "{why}");
}

#[test]
fn a_transcript_id_without_its_conference_is_refused_in_words() {
    let g = google();
    let (mut seat, mut b) = rig("mm-trbad", &g, full_store());
    seat.write("w1", "meetapi::Transcript:alone", "", json!({"cls": "Transcript", "props": {}}));
    wait(&mut seat, &mut b, "meetapi::Transcript:alone", "status", json!("error"));
    assert!(seat.cell("meetapi::Transcript:alone", "error").unwrap().to_string().contains("<conference>/<transcript>"));
}

#[test]
fn a_peer_that_stops_answers_what_is_in_flight() {
    let n = Mutex::new(0u32);
    let g = Fake::start(move |r| { if r.path() == "/token" { return token_reply(r, &n); } std::thread::sleep(std::time::Duration::from_secs(3)); (200, "{}".into()) });
    let (mut seat, mut b) = rig("mm-stop", &g, full_store());
    seat.write("w1", "meetapi::Space:a", "", json!({"cls": "Space", "props": {}}));
    for _ in 0..5 { b.tick(1.0).unwrap(); seat.pump(); std::thread::sleep(std::time::Duration::from_millis(20)); }
    b.shutdown(); seat.pump();
    assert_eq!(seat.cell("meetapi::Space:a", "status"), Some(json!("error")));
    assert!(seat.cell("meetapi::Space:a", "error").unwrap().to_string().contains("stopping"));
}
