//! The entities of the peer over the shared-memory link, with no microphone and no model (docs/voice-peer.md): `Mic:main` and its `utterances` list, which is how the seat finds the
//! `Utterance:<n>` cells (a seat reads only ids it knows; the list names them the way `os::Processes:running.members` names the processes).
mod common;
use common::*;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use graphlink_voice::bridge::Bridge;
use serde_json::json;

fn rig(tag: &str, keep: usize) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, keep);
    for _ in 0..30 { b.tick().unwrap(); seat.pump(); }
    (seat, b)
}
fn turn(seat: &mut FakeSeat, b: &mut Bridge) { for _ in 0..10 { b.tick().unwrap(); seat.pump(); } }
fn refusal(seat: &FakeSeat, wid: &str) -> Option<Option<String>> { seat.events.iter().find_map(|e| if let Event::Op(Op::Res { wid: w, refused }) = e { (w == wid).then(|| refused.clone()) } else { None }) }

#[test]
fn the_mic_starts_muted_with_no_utterances_and_only_muted_can_be_written() {
    let (mut seat, mut b) = rig("mic", 3);
    assert_eq!(seat.cell("voice::Mic:main", "state"), Some(json!("muted")));
    assert_eq!(seat.cell("voice::Mic:main", "utterances"), Some(json!([])));
    seat.write("w1", "voice::Mic:main", "muted", json!(false));
    seat.write("w2", "voice::Mic:main", "state", json!("x"));
    seat.write("w3", "voice::Utterance:1", "text", json!("x"));
    turn(&mut seat, &mut b);
    assert!(!b.muted());
    assert_eq!(refusal(&seat, "w1"), Some(None));
    assert!(matches!(refusal(&seat, "w2"), Some(Some(_))) && matches!(refusal(&seat, "w3"), Some(Some(_))));
    assert_eq!(seat.cell("voice::Mic:main", "state"), Some(json!("listening")));
}

#[test]
fn the_utterances_list_names_the_kept_ids_and_follows_the_retiring_of_the_old_ones() {
    let (mut seat, mut b) = rig("list", 2);
    let mut ids = vec![];
    for (i, text) in ["one", "two", "three"].iter().enumerate() {
        b.add_utterance(text, 100.0 + i as f64, 900, 0.9, 0.5, "en", &[0.5]);
        turn(&mut seat, &mut b);
        let list = seat.cell("voice::Mic:main", "utterances").expect("the list");
        let list: Vec<String> = list.as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        assert!(list.len() <= 2, "at most --keep ids: {list:?}");
        let newest = list.last().unwrap().clone();
        assert_eq!(seat.cell(&newest, "text"), Some(json!(text)), "the id on the list is a cell the seat can read");
        ids.push(newest);
    }
    assert_eq!(seat.cell("voice::Mic:main", "utterances"), Some(json!([ids[1], ids[2]])));
    assert_eq!(seat.cell(&ids[0], "text"), None, "the retired utterance is gone");
    assert_eq!(seat.cell(&ids[2], "lang"), Some(json!("en")));
}

#[test]
fn a_batch_is_one_receipt_and_a_refused_write_in_it_refuses_the_batch() {
    let (mut seat, mut b) = rig("mic-batch", 3);
    seat.write_batch("b1", &[("voice::Mic:main", "muted", json!(false)), ("voice::Mic:main", "state", json!("x"))]);
    turn(&mut seat, &mut b);
    let r = seat.receipts("b1");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    seat.write_batch("b2", &[("voice::Mic:main", "muted", json!(false)), ("voice::Mic:main", "muted", json!(true))]);
    turn(&mut seat, &mut b);
    assert_eq!(seat.receipts("b2"), vec![None]);
    assert!(b.muted(), "applied in order: the last one stands");
}
