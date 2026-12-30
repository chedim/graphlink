//! The inbox of the mind (`<ns>::Unprocessed.add`): the seat appends work with a write, or with the batch of one setter run (`Op::WrBatch`): each `add` of the batch reaches the model's window, in order.
use graphlink_core::frame::Op;
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::transport::Transport;
use graphlink_react::handler::{Config, Handler};
use graphlink_react::peer::Peer;
use graphlink_shm::v2::V2Params;
use graphlink_shm::{remove_region, Shm};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
fn the_adds_of_a_batch_all_reach_the_window_in_order() {
    let dir = std::env::temp_dir().join(format!("gr-inbox-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sse = format!("data: {}\ndata: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\ndata: [DONE]\nglstatus:200\n", serde_json::to_string(&json!({"choices": [{"delta": {"content": "ok"}}]})).unwrap());
    let replyfile = dir.join("reply");
    std::fs::write(&replyfile, sse).unwrap();
    let request = dir.join("request");
    let fake = dir.join("fake-curl");
    std::fs::write(&fake, format!("#!/bin/sh\nf=$(cat | sed -n 's/^data-binary = \"@\\(.*\\)\"$/\\1/p')\ncat \"$f\" > {}\ncat {}\n", request.display(), replyfile.display())).unwrap();
    { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap(); }

    let name = format!("inbox{}", std::process::id() % 100000);
    for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
    let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
    let mut seat = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![1, 2], initiator: true });
    ctl.send(&seat.open()).unwrap();
    let params = V2Params { queue_bytes: 8_192, window: 1_000, stall_s: 60.0, reassembly_bytes: 1_000_000 };
    let mut peer = Peer::attach(&name, "mind", "test", params).unwrap();
    let mut handler = Handler::new(Config { ns: "mind".into(), os_ns: "os".into(), curl_bin: fake.display().to_string(), base_url: "http://127.0.0.1:1".into(), model: "m".into(), key_env: None, term_wait: Duration::from_secs(1) });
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
    drive(&mut handler, &mut peer, &mut ctl, &mut seat, 20);
    let f = seat.send(vec![Op::WrBatch { wid: "b1".into(), writes: vec![("mind::Unprocessed".into(), "add".into(), json!("first job")), ("mind::Unprocessed".into(), "add".into(), json!("second job"))] }]).unwrap();
    ctl.send(&f).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let mut got = String::new();
    while Instant::now() < end {
        drive(&mut handler, &mut peer, &mut ctl, &mut seat, 5);
        got = std::fs::read_to_string(&request).unwrap_or_default();
        if got.contains("second job") { break; }
    }
    let (a, b) = (got.find("first job"), got.find("second job"));
    assert!(a.is_some() && b.is_some() && a < b, "both adds are in the window, in order: {got}");
    handler.shutdown();
    for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
    let _ = std::fs::remove_dir_all(&dir);
}
