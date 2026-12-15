//! P3: a GOAL LANE -- a per-goal-chat batch loop, isolated from the main chat. A `Vm:<ns>.lanes` SIGNAL carrying a pending lane message makes the reactor call the model
//! for THAT chat and forward the reply as ONE c1f program to a Cliff node whose `reply_chat` is that chat, so the seat speaks it into the goal chat (goalgraph collects it
//! there). This drives the real turn state with a fake curl, the level the pure `window()` tests never reach.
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
fn a_goal_lane_answers_into_its_own_chat() {
    let dir = std::env::temp_dir().join(format!("gr-lane-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // the fake model always answers with a program whose value is a planner verdict
    let reply = "'PLANNED ok'";
    let sse = format!(
        "data: {}\ndata: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\ndata: [DONE]\nglstatus:200\n",
        serde_json::to_string(&json!({"choices": [{"delta": {"content": reply}}]})).unwrap()
    );
    let replyfile = dir.join("reply");
    std::fs::write(&replyfile, sse).unwrap();
    let fake = dir.join("fake-curl");
    std::fs::write(&fake, format!("#!/bin/sh\ncat >/dev/null &\ncat {}\n", replyfile.display())).unwrap();
    { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap(); }

    let name = format!("lane{}", std::process::id() % 100000);
    for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
    let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
    let mut seat = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![1, 2], initiator: true });
    ctl.send(&seat.open()).unwrap();
    let params = V2Params { queue_bytes: 8_192, window: 1_000, stall_s: 60.0, reassembly_bytes: 1_000_000 };
    let mut peer = Peer::attach_with(&name, "mind", &NUMBERS, Some(params)).unwrap();
    let mut handler = Handler::new(Config { ns: "mind".into(), curl_bin: fake.display().to_string(), base_url: "http://127.0.0.1:1".into(), model: "m".into(), key_env: None, door_url: None, door_token: None, term_wait: Duration::from_secs(1), reasoning: None, connector_ns: None });

    let mut cliffs: Vec<(String, String)> = vec![];   // the (prop, value) writes to a `membrane::Cliff:mind:g*` node
    let step = |handler: &mut Handler, peer: &mut Peer, ctl: &mut Shm, seat: &mut Link, cliffs: &mut Vec<(String, String)>| {
        handler.tick(peer).unwrap();
        while let Some(f) = ctl.recv().unwrap() {
            let (evs, _) = seat.receive(f);
            for e in evs {
                if let Event::Op(Op::Wr { id, prop, value, .. }) = &e {
                    if id.starts_with("membrane::Cliff:mind:g") { cliffs.push((prop.clone(), value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string()))); }
                }
                if let Event::Op(Op::Changes { qid, .. }) = e {
                    let f = seat.send(vec![Op::Page { qid, rows: vec![], next: None, total: Some(0) }]).unwrap();
                    ctl.send(&f).unwrap();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    for _ in 0..20 { step(&mut handler, &mut peer, &mut ctl, &mut seat, &mut cliffs); }   // subscribe + the first beat

    // a goal lane is pending in the chat `goal-x` (the reactor learns it from `Vm:mind.lanes`)
    let f = seat.send(vec![Op::Signal { seq: 1.0, eid: "Vm:mind".into(), cls: "Vm".into(), prop: "lanes".into(),
        value: json!([{"chat": "goal-x", "id": "m1", "text": "PLAN IT", "pick": ""}]), by: "host:goalgraph".into() }]).unwrap();
    ctl.send(&f).unwrap();

    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !cliffs.iter().any(|(p, v)| p == "reply_msg" && v == "membrane::Chat:goal-x:message:m1") {
        step(&mut handler, &mut peer, &mut ctl, &mut seat, &mut cliffs);
    }
    assert!(cliffs.iter().any(|(p, v)| p == "reply_msg" && v == "membrane::Chat:goal-x:message:m1"), "the lane reply is written onto its lane message: {cliffs:?}");
    assert!(cliffs.iter().any(|(p, v)| p == "code" && v == "'PLANNED ok'"), "and carries the model's program (its value is the verdict): {cliffs:?}");

    handler.shutdown();
    for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
    let _ = std::fs::remove_dir_all(&dir);
}
