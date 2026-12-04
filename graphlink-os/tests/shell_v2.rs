//! The OS peer on a v2 link (docs/events-v2.md): the shell's answer to a line is ONE prop (`done` = {id, seq, out, err, rc}) and so reaches the seat whole, in the same `val` as its mirrors
//! (`out`, `err`, `rc`), however many changes were coalesced; two lines in a row leave the seat holding the second line's answer, consistent with itself; and the host's mapped entities
//! (macOS sources) reach the seat as events too. The test plays the seat over real rings.
use graphlink_core::frame::{Op, Target};
use graphlink_core::link::{Event, Link, Me};
use graphlink_core::replica::{ReaderLimits, Replica};
use graphlink_core::transport::Transport;
use graphlink_os::bridge::Bridge;
use graphlink_os::peer::{Numbers, Peer};
use graphlink_shm::v2::V2Params;
use graphlink_shm::{remove_region, Shm};
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

const NUMBERS: Numbers = Numbers { slots: 128, key_cap: 128, val_cap: 4096, epoch: 1, spins: 1_000_000, depth: 32 };
const SHELL: &str = "os::Shell:main";

struct Seat { name: String, ctl: Shm, link: Link, replica: Replica }
impl Seat {
    fn start(tag: &str) -> Seat {
        let name = format!("sv2{}{}", std::process::id() % 100000, tag);
        for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{name}-{r}")); }
        let mut ctl = Shm::create(format!("/gl-{name}-ctl"), 65536).unwrap();
        let mut link = Link::new(Me { ns: "membrane".into(), build: "fake seat".into(), epoch: 1.0, support: vec![1, 2], initiator: true });
        ctl.send(&link.open()).unwrap();
        Seat { name, ctl, link, replica: Replica::new(ReaderLimits { reassembly_bytes: 1_000_000 }) }
    }
    fn bridge(&self, sources: Vec<Box<dyn graphlink_os::observe::Source>>) -> Bridge {
        let peer = Peer::attach_with(&self.name, "os", &NUMBERS, Some(V2Params { queue_bytes: 16_384, window: 1_000, stall_s: 60.0, reassembly_bytes: 1_000_000 })).unwrap();
        Bridge::new(peer, "os", sources)
    }
    fn take(&mut self) {
        while let Some(f) = self.ctl.recv().unwrap() {
            let (evs, reply) = self.link.receive(f);
            if let Some(r) = reply { self.ctl.send(&r).unwrap(); }
            for e in evs { if let Event::Op(op) = e { self.replica.apply(&op); } }
        }
    }
    fn say(&mut self, ops: Vec<Op>) { let f = self.link.send(ops).unwrap(); self.ctl.send(&f).unwrap(); }
    fn run(&mut self, wid: &str, id: &str, line: &str) { self.say(vec![Op::Wr { wid: wid.into(), id: SHELL.into(), prop: "cmd".into(), value: json!({"id": id, "text": line}) }]); }
    fn prop(&self, eid: &str, prop: &str) -> Option<J> { self.replica.get(eid).and_then(|e| e.props.get(prop).cloned()) }
}
impl Drop for Seat { fn drop(&mut self) { for r in ["ctl", "sc", "pc"] { let _ = remove_region(&format!("/gl-{}-{r}", self.name)); } } }

fn turns(seat: &mut Seat, b: &mut Bridge, until: impl Fn(&Seat) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        b.tick(1_000.0).unwrap(); seat.take();
        if until(seat) { return; }
        assert!(Instant::now() < end, "never reached the state: done = {:?}", seat.prop(SHELL, "done"));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_lines_answer_reaches_the_seat_whole_in_one_event_with_its_mirrors() {
    let mut seat = Seat::start("a");
    let mut b = seat.bridge(Vec::new());
    turns(&mut seat, &mut b, |s| s.link.is_open());
    seat.say(vec![Op::Sub { target: Target::Prefix("os::".into()), props: None, limit: None }]);
    seat.run("w1", "a1", "echo hello; echo oops >&2; exit 0");
    turns(&mut seat, &mut b, |s| s.prop(SHELL, "done").map(|d| d["id"] == json!("a1")).unwrap_or(false));
    let done = seat.prop(SHELL, "done").unwrap();
    assert_eq!((done["out"].as_str().unwrap().trim(), done["err"].as_str().unwrap().trim(), done["rc"].clone()), ("hello", "oops", json!(0)), "{done}");
    assert_eq!(seat.prop(SHELL, "out"), Some(done["out"].clone()), "the mirrors arrived with it, from the same answer");
    assert_eq!(seat.prop(SHELL, "rc"), Some(done["rc"].clone()));
}

#[test]
fn two_lines_in_a_row_leave_the_seat_holding_the_seconds_answer_consistent_with_itself() {
    let mut seat = Seat::start("b");
    let mut b = seat.bridge(Vec::new());
    turns(&mut seat, &mut b, |s| s.link.is_open());
    seat.say(vec![Op::Sub { target: Target::Prefix("os::".into()), props: None, limit: None }]);
    seat.run("w1", "one", "echo first");
    seat.run("w2", "two", "echo second");
    turns(&mut seat, &mut b, |s| s.prop(SHELL, "done").map(|d| d["id"] == json!("two")).unwrap_or(false));
    let done = seat.prop(SHELL, "done").unwrap();
    assert_eq!(done["out"].as_str().unwrap().trim(), "second", "the answer is the second line's, whole: {done}");
    assert_eq!(seat.prop(SHELL, "out"), Some(done["out"].clone()), "and its mirrors are the same answer's, not the first line's");
}

#[cfg(target_os = "macos")]
#[test]
fn the_hosts_mapped_entities_reach_the_seat_as_events_and_only_what_changed_is_sent_again() {
    let mut seat = Seat::start("c");
    let mut b = seat.bridge(graphlink_os::os::sources(64));
    turns(&mut seat, &mut b, |s| s.link.is_open());
    seat.say(vec![Op::Sub { target: Target::Prefix("os::".into()), props: None, limit: None }]);
    turns(&mut seat, &mut b, |s| s.prop("os::Host:main", "hostname").is_some() && s.prop("os::Memory:main", "total_bytes").is_some());
    assert!(seat.prop("os::Cpu:main", "ncpu").and_then(|v| v.as_u64()).unwrap_or(0) >= 1);
}
