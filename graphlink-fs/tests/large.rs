//! A file of any size goes through (README.md, "No limit on a file's size"): over protocol v2 the link chunks a value, so a 20 MiB `content` is published whole, and a file of any size is written as append acts of pieces.
//! The seat is played over the real rings with no cell table, as a v2 seat will be (the same rig as graphlink-os's tests/peer_v2.rs).
use graphlink_core::frame::Op;
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{ReaderLimits, Replica};
use graphlink_core::transport::Transport;
use graphlink_fs::bridge::Bridge;
use graphlink_fs::peer::{Numbers, Peer};
use graphlink_shm::v2::V2Params;
use graphlink_shm::{remove_region, Shm};
use serde_json::json;
use std::time::{Duration, Instant};

const NUMBERS: Numbers = Numbers { slots: 128, key_cap: 128, val_cap: 4096, epoch: 1, spins: 1_000_000, depth: 32 };
const MIB: usize = 1024 * 1024;

struct Seat { name: String, ctl: Shm, link: Link, replica: Replica }
impl Seat {
    fn start(tag: &str, reassembly_bytes: usize) -> Seat {
        let name = format!("fl{}{}", std::process::id() % 100000, tag);
        for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
        let mut link = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![1, 2], initiator: true });
        ctl.send(&link.open()).unwrap();
        Seat { name, ctl, link, replica: Replica::new(ReaderLimits { reassembly_bytes }) }
    }
    fn take(&mut self) {
        while let Some(f) = self.ctl.recv().unwrap() {
            let (evs, reply) = self.link.receive(f);
            if let Some(r) = reply { self.ctl.send(&r).unwrap(); }
            for e in evs { if let Event::Op(op) = e { self.replica.apply(&op); } }
        }
    }
    fn write(&mut self, wid: &str, id: &str, prop: &str, value: serde_json::Value) {
        let f = self.link.send(vec![Op::Wr { wid: wid.into(), id: id.into(), prop: prop.into(), value }]).unwrap();
        self.ctl.send(&f).unwrap();
    }
}
impl Drop for Seat { fn drop(&mut self) { for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{}-{r}", self.name)); } } }

fn rig(tag: &str, root: &std::path::Path, reassembly_bytes: usize) -> (Seat, Bridge) {
    let mut seat = Seat::start(tag, reassembly_bytes);
    let params = V2Params { queue_bytes: 4 * MIB, window: 1_000, stall_s: 600.0, reassembly_bytes };
    let peer = Peer::attach_with(&seat.name, "fs", &NUMBERS, Some(params)).unwrap();
    let mut b = Bridge::new(peer, "fs", root.to_path_buf());
    for _ in 0..30 { b.tick(1.0).unwrap(); seat.take(); }
    (seat, b)
}
fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("gl-fs-large-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d
}
fn content_len(seat: &Seat, eid: &str) -> Option<usize> { seat.replica.get(eid).and_then(|e| e.props.get("content")).and_then(|c| c.as_str()).map(str::len) }
fn pump_until(seat: &mut Seat, b: &mut Bridge, what: &str, mut done: impl FnMut(&Seat) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        b.tick(1.0).unwrap(); seat.take();
        if done(seat) { return; }
        assert!(Instant::now() < end, "{what}: never happened");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_file_of_20_mib_is_published_whole_over_v2() {
    let root = dir("read");
    let text: String = (0..20 * MIB).map(|i| (b'a' + (i % 26) as u8) as char).collect();
    std::fs::write(root.join("big.txt"), &text).unwrap();
    let (mut seat, mut b) = rig("read", &root, 64 * MIB);
    seat.write("w1", "fs::File:big.txt", "", json!({"cls": "File", "props": {}}));
    pump_until(&mut seat, &mut b, "the whole content", |s| content_len(s, "fs::File:big.txt") == Some(20 * MIB));
    assert_eq!(seat.replica.get("fs::File:big.txt").unwrap().props["content"].as_str().unwrap(), text);
    assert_eq!(seat.replica.get("fs::File:big.txt").unwrap().props["size"], json!(20 * MIB));
}

#[test]
fn a_file_larger_than_the_seats_reassembly_bytes_is_the_seats_refusal_not_the_peers() {
    let root = dir("refused");
    std::fs::write(root.join("big.txt"), vec![b'x'; 3 * MIB]).unwrap();
    let (mut seat, mut b) = rig("refused", &root, MIB);   // the seat's replica holds 1 MiB of half-received value
    seat.write("w1", "fs::File:big.txt", "", json!({"cls": "File", "props": {}}));
    pump_until(&mut seat, &mut b, "the refusal", |s| s.replica.get("fs::File:big.txt").is_some_and(|e| e.refused.is_some() || e.props.contains_key("size")));
    for _ in 0..200 { b.tick(1.0).unwrap(); seat.take(); }
    assert_eq!(content_len(&seat, "fs::File:big.txt"), None, "the seat's reassembly_bytes is the only bound, and it is the seat's number");
}

#[test]
fn a_file_of_any_size_is_written_as_appended_pieces_and_a_write_that_fits_the_ring_is_one_frame() {
    let root = dir("write");
    let (mut seat, mut b) = rig("write", &root, 64 * MIB);
    // one frame: it fits the 64 KiB ring
    let small = "s".repeat(30_000);
    seat.write("w0", "fs::File:small.txt", "", json!({"cls": "File", "props": {"content": small}}));
    // pieces: 20 MiB in 640 appends of 32 KiB
    seat.write("w1", "fs::File:big.txt", "", json!({"cls": "File", "props": {}}));
    let piece = "p".repeat(32 * 1024);
    for n in 0..640 {
        seat.write(&format!("a{n}"), &format!("fs::File:big.txt:append:{n}"), "", json!({"cls": "Append", "props": {"text": piece}}));
        b.tick(1.0).unwrap(); seat.take();
    }
    pump_until(&mut seat, &mut b, "the file on the disk", |_| std::fs::metadata(root.join("big.txt")).map(|m| m.len() == 20 * MIB as u64).unwrap_or(false));
    assert_eq!(std::fs::read_to_string(root.join("small.txt")).unwrap(), small);
    assert!(std::fs::read(root.join("big.txt")).unwrap().iter().all(|c| *c == b'p'));
}
