//! A waiting message is ANSWERED and does NOT linger: after the mind answers a person's message, the NEXT turn's window must not list it as "message waiting" again.
//! This drives the reactor's real TURN STATE (the queue, the batch snapshot, the marking) across TWO messages -- the level the pure `window()` tests never reach, and
//! the level the "answers the previous message" bug lived at. The fake model answers with a NON-pure reply (a banner edit AND the send), the shape the real model makes.
use graphlink_core::frame::Op;
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_react::handler::{Config, Handler};
use graphlink_react::peer::{Numbers, Peer};
use graphlink_shm::v2::V2Params;
use graphlink_shm::{remove_region, Shm};
use serde_json::json;
use std::time::{Duration, Instant};

const NUMBERS: Numbers = Numbers { slots: 64, key_cap: 128, val_cap: 4096, epoch: 1, spins: 1_000_000, depth: 32 };

#[test]
fn a_message_is_not_left_waiting_after_it_is_answered() {
    let dir = std::env::temp_dir().join(format!("gr-queue-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // the fake curl: swallow its request, then print a reply: a NON-pure answer (a banner edit AND the send) -- the send must still answer the batch.
    let reply = "<run>('Banner:admin:main').words = 'x'</run><run>membrane::Chat:main.send = 'ok'</run>";
    let sse = format!(
        "data: {}\ndata: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\ndata: [DONE]\nglstatus:200\n",
        serde_json::to_string(&json!({"choices": [{"delta": {"content": reply}}]})).unwrap()
    );
    let replyfile = dir.join("reply");
    std::fs::write(&replyfile, sse).unwrap();
    let fake = dir.join("fake-curl");
    std::fs::write(&fake, format!("#!/bin/sh\ncat >/dev/null &\ncat {}\n", replyfile.display())).unwrap();
    { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap(); }

    let name = format!("queue{}", std::process::id() % 100000);
    for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
    let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
    let mut seat = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![1, 2], initiator: true });
    ctl.send(&seat.open()).unwrap();
    let params = V2Params { queue_bytes: 8_192, window: 1_000, stall_s: 60.0, reassembly_bytes: 1_000_000 };
    let mut peer = Peer::attach_with(&name, "mind", &NUMBERS, Some(params)).unwrap();
    let mut handler = Handler::new(Config { ns: "mind".into(), curl_bin: fake.display().to_string(), base_url: "http://127.0.0.1:1".into(), model: "m".into(), key_env: None, door_url: None, door_token: None, term_wait: Duration::from_secs(1), reasoning: None, connector_ns: None });

    // drive the mind + the seat: tick the handler, answer the seat's ops (the beat asks for a Page), sleep so the fake curl finishes
    let drive = |handler: &mut Handler, peer: &mut Peer, ctl: &mut Shm, seat: &mut Link, steps: usize| {
        for _ in 0..steps {
            handler.tick(peer).unwrap();
            while let Some(f) = ctl.recv().unwrap() {
                let (evs, _) = seat.receive(f);
                for e in evs {
                    if let Event::Op(Op::Changes { qid, .. }) = e {
                        let f = seat.send(vec![Op::Page { qid, rows: vec![], next: None, total: Some(0) }]).unwrap();
                        ctl.send(&f).unwrap();
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let signal = |ctl: &mut Shm, seat: &mut Link, seq: f64, eid: &str, text: &str, at: f64| {
        let f = seat.send(vec![Op::Signal { seq, eid: "Vm:mind".into(), cls: "Vm".into(), prop: "unprocessed".into(),
            value: json!({"eid": eid, "text": text, "sent_by": "person", "at": at}), by: "host:door".into() }]).unwrap();
        ctl.send(&f).unwrap();
    };

    drive(&mut handler, &mut peer, &mut ctl, &mut seat, 20);   // subscribe + the first beat

    // msg1 arrives; drive until the mind has answered it
    let m1 = "membrane::Chat:main:message:m1";
    signal(&mut ctl, &mut seat, 1.0, m1, "one", 100.0);
    drive(&mut handler, &mut peer, &mut ctl, &mut seat, 3);   // let the mind SEE msg1 (the owed) and start its turn
    let end = Instant::now() + Duration::from_secs(10);
    while handler.owed().iter().any(|(e, _)| e == m1) && Instant::now() < end { drive(&mut handler, &mut peer, &mut ctl, &mut seat, 5); }
    assert!(!handler.owed().iter().any(|(e, _)| e == m1), "msg1 must be marked answered -- it must NOT linger in the owed: {:?}", handler.owed());

    // msg2 arrives; the window's action must be ONLY msg2 -- never msg1 again (the "answers the previous message" bug)
    let m2 = "membrane::Chat:main:message:m2";
    signal(&mut ctl, &mut seat, 2.0, m2, "two", 200.0);
    drive(&mut handler, &mut peer, &mut ctl, &mut seat, 5);
    let owed = handler.owed();
    assert!(owed.iter().any(|(e, _)| e == m2), "msg2 is the waiting message: {owed:?}");
    assert!(!owed.iter().any(|(e, _)| e == m1), "msg1 must NOT be waiting again when msg2 arrives: {owed:?}");

    handler.shutdown();
    for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
    let _ = std::fs::remove_dir_all(&dir);
}
