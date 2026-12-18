//! Frames and version negotiation (docs/frames.md).
use std::collections::BTreeMap;

use graphlink_core::frame::{negotiate, Frame, Negotiated, Op, QueryBy, Seek, Target, ValBody, VERSION, V3};
use serde_json::json;

fn roundtrip(f: &Frame) -> Frame { Frame::decode(&f.encode()).expect("decodes") }

#[test]
fn a_frame_with_every_op_survives_encode_then_decode() {
    let f = Frame { v: VERSION, n: 7, ack: 4, ops: vec![
        Op::Hello { ns: "kitchen".into(), build: "b1".into(), epoch: 3.0, have: BTreeMap::from([("kitchen::Lamp:desk".to_string(), 12.0)]), support: vec![1], token: None, pack: None, seek: None },
        Op::Failed { support: vec![1, 2], why: "no common version".into() },
        Op::Sub { target: Target::Id("kitchen::Lamp:desk".into()), props: Some(vec!["power".into()]), limit: None },
        Op::Sub { target: Target::Prefix("kitchen::".into()), props: None, limit: Some(50) },
        Op::Unsub { target: Target::Id("kitchen::Lamp:desk".into()) },
        Op::Val { id: "kitchen::Lamp:desk".into(), r: 13.0, t: None, rid: None, body: ValBody::Props(json!({"power": "on"})) },
        Op::Val { id: "kitchen::Lamp:desk".into(), r: 13.0, t: None, rid: Some("r1".into()), body: ValBody::Props(json!({"level": 3})) },
        Op::Val { id: "kitchen::Lamp:old".into(), r: 2.0, t: None, rid: None, body: ValBody::Gone },
        Op::Val { id: "kitchen::Safe:1".into(), r: 1.0, t: None, rid: None, body: ValBody::Refused("not yours".into()) },
        Op::Read { id: "kitchen::Lamp:desk".into(), props: vec!["level".into()], rid: "r1".into() },
        Op::Wr { wid: "w1".into(), id: "kitchen::Lamp:desk".into(), prop: "power".into(), value: json!("off") },
        Op::Res { wid: "w1".into(), refused: None },
        Op::Res { wid: "w2".into(), refused: Some("limit".into()) },
        Op::Bye { why: "done".into() },
        Op::Query { qid: "q1".into(), by: QueryBy::Prefix("kitchen::Lamp:".into()), after: Some("kitchen::Lamp:desk".into()), limit: Some(20) },
        Op::Query { qid: "q2".into(), by: QueryBy::Class("Lamp".into()), after: None, limit: None },
        Op::Page { qid: "q1".into(), rows: vec![json!({"id": "kitchen::Lamp:bed"})], next: Some("kitchen::Lamp:bed".into()), total: Some(3) },
        Op::Page { qid: "q2".into(), rows: vec![], next: None, total: None },
        Op::Changes { qid: "c1".into(), since: 42.0 },
        Op::Signals { since: 7.0 },
        Op::Signal { seq: 7.0, eid: "membrane::Chat:main:message:m1".into(), cls: "Chat".into(), prop: "page_view".into(), value: json!({"state": "done"}), by: "reactor".into() },
        Op::Signal { seq: 8.0, eid: "n::T:x".into(), cls: "T".into(), prop: "answer".into(), value: json!(null), by: "".into() },
        Op::Ack { seq: 8.0 },
        Op::Resync { have: BTreeMap::from([("kitchen::Lamp:desk".to_string(), 12.0)]) },
        Op::Pause { have: BTreeMap::new() },
    ] };
    assert_eq!(roundtrip(&f), f);
}

#[test]
fn the_wire_shape_is_the_one_in_the_spec() {
    let f = Frame { v: 1, n: 7, ack: 4, ops: vec![Op::Sub { target: Target::Id("a::B:c".into()), props: Some(vec!["x".into()]), limit: None }] };
    assert_eq!(f.encode(), json!({"v": 1, "n": 7, "ack": 4, "ops": [{"op": "sub", "id": "a::B:c", "props": ["x"]}]}));
    let g = Frame { v: 1, n: 8, ack: 7, ops: vec![Op::Res { wid: "w".into(), refused: Some("no".into()) }, Op::Val { id: "e".into(), r: 1.0, t: None, rid: Some("r9".into()), body: ValBody::Gone }] };
    assert_eq!(g.encode(), json!({"v": 1, "n": 8, "ack": 7, "ops": [{"op": "res", "wid": "w", "refused": "no"}, {"op": "val", "id": "e", "r": 1.0, "rid": "r9", "gone": true}]}));
}

#[test]
fn an_unknown_op_and_unknown_fields_are_ignored_not_an_error() {
    let wire = json!({"v": 1, "n": 1, "ack": 0, "extra": true, "ops": [
        {"op": "teleport", "to": "mars"},
        {"op": "bye", "why": "x", "future_field": 9}
    ]});
    let f = Frame::decode(&wire).unwrap();
    assert_eq!(f.ops, vec![Op::Unknown(json!({"op": "teleport", "to": "mars"})), Op::Bye { why: "x".into() }]);
    assert_eq!(f.encode()["ops"][0], json!({"op": "teleport", "to": "mars"}), "an unknown op is passed on as it came");
}

#[test]
fn a_malformed_frame_is_a_decode_error_that_names_what_is_wrong() {
    for (wire, needle) in [
        (json!([1, 2]), "object"),
        (json!({"v": 1, "n": 1, "ack": 0}), "ops"),
        (json!({"v": 1, "n": 1, "ack": 0, "ops": [5]}), "object"),
        (json!({"v": 1, "n": 1, "ack": 0, "ops": [{"nope": 1}]}), "op"),
        (json!({"v": 1, "n": 1, "ack": 0, "ops": [{"op": "wr", "wid": "w", "id": "e"}]}), "prop"),
        (json!({"v": 1, "n": "x", "ack": 0, "ops": []}), "n"),
        (json!({"v": 1, "n": 1, "ack": 0, "ops": [{"op": "hello", "ns": "a", "build": "b", "epoch": 1, "have": {}, "support": []}]}), "support"),
    ] {
        let e = Frame::decode(&wire).unwrap_err();
        assert!(e.contains(needle), "{wire} -> {e}");
    }
}

#[test]
fn a_sub_names_an_id_or_a_prefix_never_both_and_never_neither() {
    assert!(Frame::decode(&json!({"v":1,"n":1,"ack":0,"ops":[{"op":"sub"}]})).is_err());
    assert!(Frame::decode(&json!({"v":1,"n":1,"ack":0,"ops":[{"op":"sub","id":"a","prefix":"b"}]})).is_err());
}

#[test]
fn the_two_peers_speak_the_highest_version_they_share() {
    assert_eq!(negotiate(&[1, 2, 3], &[2, 3, 4]), Negotiated::Speak(3));
    assert_eq!(negotiate(&[1], &[1]), Negotiated::Speak(1));
    assert_eq!(negotiate(&[3, 1, 2], &[2, 1]), Negotiated::Speak(2), "the order of a list does not matter");
}

#[test]
fn with_no_version_in_common_the_answer_is_a_failed_with_our_own_list() {
    match negotiate(&[1, 2], &[3, 4]) {
        Negotiated::Failed(op) => assert_eq!(op, Op::Failed { support: vec![1, 2], why: "no protocol version in common: we speak [1, 2], you speak [3, 4]".into() }),
        other => panic!("{other:?}"),
    }
    assert!(matches!(negotiate(&[1], &[]), Negotiated::Failed(_)), "an empty list shares nothing");
}

#[test]
fn a_hello_is_decodable_whatever_version_it_is_written_in() {
    let wire = json!({"v": 9, "n": 1, "ack": 0, "ops": [{"op": "hello", "ns": "dev", "build": "x", "epoch": 1.0, "have": {}, "support": [7, 9]}]});
    let f = Frame::decode(&wire).unwrap();
    assert_eq!(f.v, 9);
    assert!(matches!(&f.ops[0], Op::Hello { support, .. } if support == &vec![7, 9]));
}

#[test]
fn the_query_pause_and_resync_ops_have_the_wire_shape_of_the_spec() {
    let f = Frame { v: 1, n: 1, ack: 0, ops: vec![
        Op::Query { qid: "q".into(), by: QueryBy::Class("Lamp".into()), after: None, limit: Some(5) },
        Op::Page { qid: "q".into(), rows: vec![json!({"id": "a"})], next: None, total: Some(1) },
        Op::Resync { have: BTreeMap::from([("e".to_string(), 2.0)]) },
        Op::Pause { have: BTreeMap::new() },
    ] };
    assert_eq!(f.encode()["ops"], json!([
        {"op": "q", "qid": "q", "class": "Lamp", "limit": 5},
        {"op": "page", "qid": "q", "rows": [{"id": "a"}], "total": 1},
        {"op": "resync", "have": {"e": 2.0}},
        {"op": "pause", "have": {}},
    ]));
}

#[test]
fn the_changes_op_has_the_wire_shape_of_the_spec() {
    let f = Frame { v: 1, n: 1, ack: 0, ops: vec![Op::Changes { qid: "c".into(), since: 42.0 }] };
    assert_eq!(f.encode()["ops"], json!([{"op": "changes", "qid": "c", "since": 42.0}]));
}

#[test]
fn the_signal_ops_have_the_wire_shape_of_the_spec() {
    let f = Frame { v: 1, n: 1, ack: 0, ops: vec![
        Op::Signals { since: 3.0 },
        Op::Signal { seq: 4.0, eid: "membrane::Chat:main:message:m1".into(), cls: "Chat".into(), prop: "page_view".into(), value: json!({"state": "done"}), by: "reactor".into() },
        Op::Signal { seq: 5.0, eid: "n::T:x".into(), cls: "T".into(), prop: "answer".into(), value: json!(null), by: "".into() },
        Op::Ack { seq: 5.0 },
    ] };
    assert_eq!(f.encode()["ops"], json!([
        {"op": "signals", "since": 3.0},
        {"op": "signal", "seq": 4.0, "eid": "membrane::Chat:main:message:m1", "cls": "Chat", "prop": "page_view", "value": {"state": "done"}, "by": "reactor"},
        {"op": "signal", "seq": 5.0, "eid": "n::T:x", "cls": "T", "prop": "answer", "value": null},
        {"op": "ack", "seq": 5.0},
    ]));
    assert_eq!(roundtrip(&f), f, "the signal ops survive encode then decode (a null value included)");
}

#[test]
fn a_query_names_a_prefix_or_a_class_never_both() {
    assert!(Frame::decode(&json!({"v":1,"n":1,"ack":0,"ops":[{"op":"q","qid":"q"}]})).is_err());
    assert!(Frame::decode(&json!({"v":1,"n":1,"ack":0,"ops":[{"op":"q","qid":"q","prefix":"a","class":"B"}]})).is_err());
}

#[test]
fn a_chunk_op_survives_encode_then_decode_and_has_its_wire_shape() {
    let f = Frame { v: 2, n: 1, ack: 0, ops: vec![Op::Chunk { id: "a::B:c".into(), r: 5.0, t: None, prop: "text".into(), gen: 3, part: 1, of: 4, data: "piece".into() }] };
    assert_eq!(roundtrip(&f), f);
    let in_a_group = Frame { ops: vec![Op::Chunk { id: "a::B:c".into(), r: 5.0, t: Some(3), prop: "text".into(), gen: 3, part: 1, of: 4, data: "piece".into() }], ..f.clone() };
    assert_eq!(roundtrip(&in_a_group), in_a_group);
    assert_eq!(in_a_group.encode()["ops"][0]["t"], json!(3));
    assert_eq!(f.encode()["ops"][0], json!({"op": "chunk", "id": "a::B:c", "r": 5.0, "prop": "text", "gen": 3, "part": 1, "of": 4, "data": "piece"}));
}

#[test]
fn a_seek_in_a_hello_survives_and_has_its_wire_shape() {
    let seek = Seek { ns: "kitchen".into(), ttl: 8, path: vec!["r1".into(), "r2".into()] };
    let f = Frame { v: V3, n: 1, ack: 0, ops: vec![Op::Hello { ns: "seat".into(), build: "b".into(), epoch: 1.0, have: BTreeMap::new(), support: vec![1, V3], token: None, pack: None, seek: Some(seek) }] };
    assert_eq!(roundtrip(&f), f);
    assert_eq!(f.encode()["ops"][0]["seek"], json!({"ns": "kitchen", "ttl": 8, "path": ["r1", "r2"]}));
    assert!(f.encode()["ops"][0].get("token").is_none(), "no token: none on the wire");
}

#[test]
fn a_hello_with_no_seek_has_no_seek_field_and_a_malformed_one_is_refused() {
    let plain = json!({"op": "hello", "ns": "a", "build": "b", "epoch": 1.0, "have": {}, "support": [1]});
    assert!(Frame::decode(&json!({"v": 1, "n": 1, "ack": 0, "ops": [plain]})).unwrap().encode()["ops"][0].get("seek").is_none());
    for bad in [
        json!({"op": "hello", "ns": "a", "build": "b", "epoch": 1.0, "have": {}, "support": [3], "seek": 5}),
        json!({"op": "hello", "ns": "a", "build": "b", "epoch": 1.0, "have": {}, "support": [3], "seek": {"ttl": 8}}),
        json!({"op": "hello", "ns": "a", "build": "b", "epoch": 1.0, "have": {}, "support": [3], "seek": {"ns": "x"}}),
        json!({"op": "hello", "ns": "a", "build": "b", "epoch": 1.0, "have": {}, "support": [3], "seek": {"ns": "x", "ttl": 8, "path": 1}}),
    ] {
        assert!(Frame::decode(&json!({"v": 3, "n": 1, "ack": 0, "ops": [bad]})).is_err(), "{bad}");
    }
}
