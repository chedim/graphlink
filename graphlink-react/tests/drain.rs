//! The mind keeps reading its ring while a model call is in flight (docs/events-v2.md: a peer that stops draining is a stalled reader, and a model call may take minutes). The call is a `curl`
//! child read through a channel and `tick` never blocks, so a tick polls the peer first; this test makes a call that is still running for 2 s and shows the peer acknowledging a burst of the seat's
//! frames the whole time (on a v2 link an unacknowledged frame counts against the owner's window, and a silence of `stall_s` drops the link).
use graphlink_core::frame::{Op, Target, ValBody};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_react::handler::{Config, Handler};
use graphlink_react::peer::{Numbers, Peer};
use graphlink_shm::v2::V2Params;
use graphlink_shm::{remove_region, Shm};
use serde_json::{json, Map};
use std::time::{Duration, Instant};

const NUMBERS: Numbers = Numbers { slots: 64, key_cap: 128, val_cap: 4096, epoch: 1, spins: 1_000_000, depth: 32 };

#[test]
fn the_ring_is_drained_and_acknowledged_while_a_model_call_is_in_flight() {
    let dir = std::env::temp_dir().join(format!("gr-drain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("started"); let ended = dir.join("ended");
    let fake = dir.join("fake-curl");
    std::fs::write(&fake, format!("#!/bin/sh\ncat >/dev/null &\ntouch {}\nsleep 2\ntouch {}\n", marker.display(), ended.display())).unwrap();
    { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap(); }

    let name = format!("drain{}", std::process::id() % 100000);
    for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
    let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
    let mut seat = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![1, 2], initiator: true });
    ctl.send(&seat.open()).unwrap();
    let params = V2Params { queue_bytes: 8_192, window: 1_000, stall_s: 60.0, reassembly_bytes: 1_000_000 };
    let mut peer = Peer::attach_with(&name, "mind", &NUMBERS, Some(params)).unwrap();
    let mut handler = Handler::new(Config { ns: "mind".into(), curl_bin: fake.display().to_string(), base_url: "http://127.0.0.1:1".into(), model: "m".into(), key_env: None, door_url: None, door_token: None, term_wait: Duration::from_secs(1), reasoning: None, connector_ns: None });

    // the mind subscribes; the seat publishes a person's message to its REPLICA (the owed is computed from it), so a call starts
    let mut answered = false;
    let end = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(Instant::now() < end, "the call never started");
        handler.tick(&mut peer).unwrap();
        while let Some(f) = ctl.recv().unwrap() {
            let (evs, _) = seat.receive(f);
            for e in evs {
                if let Event::Op(Op::Signals { .. }) = &e {
                    if !answered {
                        answered = true;
                        // THE MIND'S WORK is pushed as a SIGNAL of the uncovered getter `Vm:mind.unprocessed` (the last message), NOT a chat subscription.
                        let f = seat.send(vec![Op::Signal { seq: 1.0, eid: "Vm:mind".into(), cls: "Vm".into(), prop: "unprocessed".into(), value: json!({"eid": "membrane::Chat:main:message:m1", "text": "hi", "sent_by": "person"}), by: "host:door".into() }]).unwrap(); ctl.send(&f).unwrap();
                    }
                }
                if let Event::Op(Op::Changes { qid, .. }) = e {
                    if answered {
                        let row = json!({"eid": "membrane::Chat:main:message:m1", "prop": "text", "new": "hi", "by": "person", "seq": 1});
                        let f = seat.send(vec![Op::Page { qid, rows: vec![row], next: None, total: Some(1) }]).unwrap(); ctl.send(&f).unwrap();
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // the call is running (it ends in 2 s): the seat sends 40 frames; the mind must acknowledge them all while the call is still out
    assert!(!ended.exists());
    for i in 0..40 {
        let mut m = Map::new(); m.insert("n".into(), json!(i));
        let f = seat.send(vec![Op::Val { id: format!("membrane::Chat:main:message:x{i}"), r: 1.0, rid: None, body: ValBody::Props(serde_json::Value::Object(m)) }]).unwrap(); ctl.send(&f).unwrap();
    }
    let _ = Target::Id(String::new());
    let until = Instant::now() + Duration::from_millis(900);
    while seat.unacked() > 0 && Instant::now() < until {
        handler.tick(&mut peer).unwrap();
        while let Some(f) = ctl.recv().unwrap() { seat.receive(f); }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!ended.exists(), "the call was still in flight");
    assert_eq!(seat.unacked(), 0, "every frame of the burst was acknowledged while the model call was out");
    handler.shutdown();
    for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
    let _ = std::fs::remove_dir_all(&dir);
}
