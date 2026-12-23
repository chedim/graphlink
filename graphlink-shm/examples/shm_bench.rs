//! A measurement, not a test (#1143): the cell table against change events over the control rings, between two PROCESSES on one machine.
//! usage: `cargo run --release -p graphlink-shm --example shm_bench [codec|lat|thr|burst|all]` (default `all`). Std and the crate's own dependencies only; no network; every region is
//! named uniquely and removed when its owner goes. The method and the numbers are in docs/shm-bench.md.
//!
//! The owner is this process; each case starts ONE reader as a child (this same binary, `reader ...`), which prints one JSON line. Times are wall-clock microseconds (`SystemTime`), the one
//! clock both processes share; a value carries its send time in its first 16 bytes, so a 16-byte value is just the stamp.
use graphlink_core::cbor;
use graphlink_core::frame::{Frame, Op, ValBody};
use graphlink_core::transport::Transport;
use graphlink_shm::cells::{Cells, CellsReader};
use graphlink_shm::Shm;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const RING: usize = 262_144;   // the ring size Memo's peers declare (ring_bytes)
const SPINS: u64 = 1_000_000;
const DEPTH: usize = 8;

fn now_us() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros() as u64 }
/// a value of `size` bytes whose first 16 bytes are the send time in microseconds
fn value(size: usize) -> J { let mut s = format!("{:016}", now_us()); while s.len() < size { s.push('x'); } J::String(s) }
fn stamp(v: &J) -> u64 { v.as_str().and_then(|s| s.get(..16)).and_then(|s| s.parse().ok()).unwrap_or(0) }
fn key(i: usize) -> String { format!("bench::K:{i}") }
fn cell_key(i: usize) -> String { format!("{}\u{1}p", key(i)) }
fn val_frame(n: u64, id: &str, v: J) -> Frame { Frame { v: 1, n, ack: 0, ops: vec![Op::Val { id: id.to_string(), r: n as f64, t: None, rid: None, body: ValBody::Props(json!({ "p": v })) }] } }
fn pct(v: &mut Vec<u64>, p: f64) -> u64 { if v.is_empty() { return 0; } v.sort_unstable(); v[(((v.len() - 1) as f64) * p).round() as usize] }
fn lat_json(mut l: Vec<u64>) -> J { json!({ "seen": l.len(), "p50_us": pct(&mut l, 0.5), "p99_us": pct(&mut l, 0.99), "max_us": pct(&mut l, 1.0) }) }

// ---------------------------------------------------------------- readers (child processes)
fn arg(a: &[String], i: usize) -> String { a[i].clone() }
fn ready(file: &str) { std::fs::write(file, "1").unwrap(); }
fn attach_cells(name: &str) -> CellsReader { for _ in 0..500 { if let Ok(r) = CellsReader::attach(name) { return r; } std::thread::sleep(Duration::from_millis(10)); } panic!("no cells {name}") }
fn attach_shm(name: &str) -> Shm { for _ in 0..500 { if let Ok(r) = Shm::attach(name) { return r; } std::thread::sleep(Duration::from_millis(10)); } panic!("no shm {name}") }

/// reader <kind> <case> <region> <n> <nkeys> <ready> <slow_ms>
fn reader(a: &[String]) {
    let (kind, case, region, n, nkeys, rf, slow_ms) = (arg(a, 0), arg(a, 1), arg(a, 2), arg(a, 3).parse::<u64>().unwrap(), arg(a, 4).parse::<usize>().unwrap(), arg(a, 5), arg(a, 6).parse::<u64>().unwrap());
    let out = if kind == "cells" {
        let r = attach_cells(&region);
        ready(&rf);
        match case.as_str() {
            "lat" => {
                let (mut last, mut lat) = (0f64, vec![]);
                loop {
                    if let Ok(Some(c)) = r.get(&cell_key(0), SPINS, DEPTH) {
                        if c.rev > last { lat.push(now_us().saturating_sub(stamp(&c.value))); last = c.rev; if last as u64 >= n { break; } }
                    }
                }
                lat_json(lat)
            }
            "thr" => {
                while !matches!(r.get("bench::done\u{1}p", SPINS, DEPTH), Ok(Some(_))) {}
                let t = now_us();
                let ok = (0..nkeys).filter(|i| matches!(r.get(&cell_key(*i), SPINS, DEPTH), Ok(Some(c)) if c.rev >= 1.0)).count();
                json!({ "t_done_us": t, "keys_with_a_value": ok })
            }
            _ => {   // burst: a slow reader that scans all keys on each poll
                let (mut seen, mut polls, mut updates, mut scan_us) = (HashMap::<String, f64>::new(), 0u64, 0u64, 0u64);
                loop {
                    std::thread::sleep(Duration::from_millis(slow_ms));
                    let t0 = Instant::now();
                    let rows = r.scan("bench::K:", SPINS, DEPTH).unwrap();
                    scan_us += t0.elapsed().as_micros() as u64; polls += 1;
                    for (k, c) in &rows { if seen.get(k).map(|x| *x < c.rev).unwrap_or(true) { seen.insert(k.clone(), c.rev); updates += 1; } }
                    if matches!(r.get("bench::done\u{1}p", SPINS, DEPTH), Ok(Some(_))) { break; }
                }
                json!({ "t_done_us": now_us(), "polls": polls, "updates_seen": updates, "avg_scan_us": scan_us / polls.max(1) })
            }
        }
    } else {
        let mut s = attach_shm(&region);
        ready(&rf);
        let (mut lat, mut frames) = (vec![], 0u64);
        let t_start = Instant::now();
        loop {
            match s.recv().unwrap() {
                None => { if s.is_closed() { break; } continue; }
                Some(f) => {
                    frames += 1;
                    let mut done = false;
                    for op in &f.ops { if let Op::Val { id, body: ValBody::Props(p), .. } = op {
                        if id == "bench::done" { done = true; } else if case == "lat" { lat.push(now_us().saturating_sub(stamp(&p["p"]))); }
                    } }
                    if case == "lat" && f.n >= n { done = true; }
                    if done { break; }
                    if case == "burst" && slow_ms > 0 { std::thread::sleep(Duration::from_millis(slow_ms)); }
                }
            }
        }
        let _ = t_start;
        if case == "lat" { lat_json(lat) } else { json!({ "t_done_us": now_us(), "frames": frames }) }
    };
    println!("{out}");
}

// ---------------------------------------------------------------- owner
struct Run { child: std::process::Child, rf: String }
fn spawn(kind: &str, case: &str, region: &str, n: u64, nkeys: usize, slow_ms: u64) -> Run {
    let rf = format!("/tmp/{}-ready", region.trim_start_matches('/'));
    let _ = std::fs::remove_file(&rf);
    let child = Command::new(std::env::current_exe().unwrap()).args(["reader", kind, case, region, &n.to_string(), &nkeys.to_string(), &rf, &slow_ms.to_string()]).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    Run { child, rf }
}
impl Run {
    fn wait_ready(&self) { let t = Instant::now(); while !std::path::Path::new(&self.rf).exists() { assert!(t.elapsed() < Duration::from_secs(10), "the reader never attached"); std::thread::sleep(Duration::from_millis(5)); } }
    fn finish(self) -> J { let o = self.child.wait_with_output().unwrap(); let _ = std::fs::remove_file(&self.rf); serde_json::from_slice(o.stdout.split(|b| *b == b'\n').next().unwrap_or(b"null")).unwrap_or(J::Null) }
}
fn region(tag: &str) -> String { format!("/glb{}{}", std::process::id() % 100000, tag) }
fn new_cells(name: &str, nkeys: usize, size: usize) -> Cells { Cells::create(name, (nkeys + 8) as u64, 64, (size + 64) as u32, 1).unwrap() }
fn spin_until(t: Instant) { while Instant::now() < t { std::hint::spin_loop(); } }

/// one-way latency of small updates paced at `rate`/s to ONE key (events: one frame each)
fn lat(kind: &str, size: usize, n: u64, rate: u64) -> J {
    let name = region(&format!("l{kind}{size}"));
    let gap = Duration::from_micros(1_000_000 / rate);
    if kind == "cells" {
        let mut c = new_cells(&name, 1, size);
        let r = spawn(kind, "lat", &name, n, 1, 0); r.wait_ready();
        let mut next = Instant::now();
        for i in 1..=n { spin_until(next); next += gap; c.put(&cell_key(0), i as f64, &value(size)).unwrap(); }
        r.finish()
    } else {
        let mut s = Shm::create(&name, RING).unwrap();
        let r = spawn(kind, "lat", &name, n, 1, 0); r.wait_ready();
        let mut next = Instant::now();
        for i in 1..=n { spin_until(next); next += gap; s.send(&val_frame(i, &key(0), value(size))).unwrap(); }
        while s.pending_bytes() > 0 { s.flush(); }
        r.finish()
    }
}

/// as many changes as the owner can make over `nkeys` keys; then how long until the reader has the final state
fn thr(kind: &str, size: usize, n: u64, nkeys: usize) -> J {
    let name = region(&format!("t{kind}{size}"));
    if kind == "cells" {
        let mut c = new_cells(&name, nkeys, size);
        let r = spawn(kind, "thr", &name, n, nkeys, 0); r.wait_ready();
        let t0 = now_us();
        for i in 0..n { c.put(&cell_key(i as usize % nkeys), (i + 1) as f64, &value(size)).unwrap(); }
        let t_issued = now_us();
        c.put("bench::done\u{1}p", 1.0, &json!(1)).unwrap();
        let o = r.finish();
        let done = o["t_done_us"].as_u64().unwrap();
        json!({ "changes": n, "issue_s": (t_issued - t0) as f64 / 1e6, "final_state_s": (done - t0) as f64 / 1e6, "changes_per_s": n as f64 / ((done - t0) as f64 / 1e6), "reader_saw": o["keys_with_a_value"] })
    } else {
        let mut s = Shm::create(&name, RING).unwrap();
        let r = spawn(kind, "thr", &name, n, nkeys, 0); r.wait_ready();
        let (t0, mut peak) = (now_us(), 0usize);
        for i in 0..n { s.send(&val_frame(i + 1, &key(i as usize % nkeys), value(size))).unwrap(); peak = peak.max(s.pending_bytes()); }
        let t_issued = now_us();
        s.send(&val_frame(n + 1, "bench::done", json!(1))).unwrap();
        while s.pending_bytes() > 0 { s.flush(); peak = peak.max(s.pending_bytes()); }
        let t_flushed = now_us();
        let o = r.finish();
        let done = o["t_done_us"].as_u64().unwrap();
        json!({ "changes": n, "issue_s": (t_issued - t0) as f64 / 1e6, "flushed_s": (t_flushed - t0) as f64 / 1e6, "final_state_s": (done - t0) as f64 / 1e6, "changes_per_s": n as f64 / ((done - t0) as f64 / 1e6), "peak_pending_bytes": peak, "frames_read": o["frames"] })
    }
}

/// 10,000 changes to `nkeys` keys of 1 KB, as a burst, to a reader that sleeps `slow_ms` between reads. mode: cells | events | events-coalesced
fn burst(mode: &str, n: u64, nkeys: usize, slow_ms: u64) -> J {
    let size = 1024;
    let name = region(&format!("b{}", mode.len()));
    if mode == "cells" {
        let mut c = new_cells(&name, nkeys, size);
        let r = spawn("cells", "burst", &name, n, nkeys, slow_ms); r.wait_ready();
        let t0 = now_us();
        for i in 0..n { c.put(&cell_key(i as usize % nkeys), (i + 1) as f64, &value(size)).unwrap(); }
        let t_issued = now_us();
        c.put("bench::done\u{1}p", 1.0, &json!(1)).unwrap();
        let o = r.finish();
        json!({ "owner_issue_ms": (t_issued - t0) as f64 / 1e3, "final_state_ms": (o["t_done_us"].as_u64().unwrap() - t0) as f64 / 1e3, "updates_the_reader_saw": o["updates_seen"], "reader_polls": o["polls"], "avg_scan_us": o["avg_scan_us"] })
    } else {
        let mut s = Shm::create(&name, RING).unwrap();
        let r = spawn("events", "burst", &name, n, nkeys, slow_ms); r.wait_ready();
        let coalesce = mode == "events-coalesced";
        let (t0, mut peak, mut sent, mut seq) = (now_us(), 0usize, 0u64, 0u64);
        let mut dirty: BTreeMap<String, J> = BTreeMap::new();
        let send_dirty = |s: &mut Shm, dirty: &mut BTreeMap<String, J>, sent: &mut u64, seq: &mut u64| { for (k, v) in std::mem::take(dirty) { *seq += 1; s.send(&val_frame(*seq, &k, v)).unwrap(); *sent += 1; } };
        for i in 0..n {
            let (k, v) = (key(i as usize % nkeys), value(size));
            if coalesce { dirty.insert(k, v); s.flush(); if s.pending_bytes() == 0 { send_dirty(&mut s, &mut dirty, &mut sent, &mut seq); } }
            else { seq += 1; s.send(&val_frame(seq, &k, v)).unwrap(); sent += 1; }
            peak = peak.max(s.pending_bytes());
        }
        let t_issued = now_us();
        // the rest: the owner keeps flushing (and, coalescing, sends what is still dirty when the ring has room)
        loop { s.flush(); if coalesce && !dirty.is_empty() && s.pending_bytes() == 0 { send_dirty(&mut s, &mut dirty, &mut sent, &mut seq); } peak = peak.max(s.pending_bytes()); if s.pending_bytes() == 0 && dirty.is_empty() { break; } }
        s.send(&val_frame(seq + 1, "bench::done", json!(1))).unwrap();
        while s.pending_bytes() > 0 { s.flush(); }
        let o = r.finish();
        json!({ "owner_issue_ms": (t_issued - t0) as f64 / 1e3, "final_state_ms": (o["t_done_us"].as_u64().unwrap() - t0) as f64 / 1e3, "frames_sent": sent, "frames_read": o["frames"], "peak_pending_bytes": peak })
    }
}

/// the CPU of the encodings alone, in one process: a Val frame as JSON text (what the ring carries) and as CBOR, and a cell put/get
fn codec(size: usize, iters: u32) -> J {
    let f = val_frame(1, &key(0), value(size));
    let t = Instant::now(); let mut text = String::new(); for _ in 0..iters { text = f.encode().to_string(); } let json_enc = t.elapsed().as_nanos() as f64 / iters as f64;
    let t = Instant::now(); for _ in 0..iters { let j: J = serde_json::from_str(&text).unwrap(); let _ = Frame::decode(&j).unwrap(); } let json_dec = t.elapsed().as_nanos() as f64 / iters as f64;
    let t = Instant::now(); let mut bin = vec![]; for _ in 0..iters { bin = cbor::encode(&f.encode()); } let cbor_enc = t.elapsed().as_nanos() as f64 / iters as f64;
    let t = Instant::now(); for _ in 0..iters { let j = cbor::decode(&bin, 16).unwrap(); let _ = Frame::decode(&j).unwrap(); } let cbor_dec = t.elapsed().as_nanos() as f64 / iters as f64;
    let name = region(&format!("c{size}"));
    let mut c = new_cells(&name, 4, size); let v = value(size);
    let t = Instant::now(); for i in 0..iters { c.put(&cell_key(0), (i + 1) as f64, &v).unwrap(); } let put = t.elapsed().as_nanos() as f64 / iters as f64;
    let t = Instant::now(); for _ in 0..iters { let _ = c.get(&cell_key(0), SPINS, DEPTH).unwrap(); } let get = t.elapsed().as_nanos() as f64 / iters as f64;
    json!({ "value_bytes": size, "frame_json_bytes": text.len(), "frame_cbor_bytes": bin.len(), "json_encode_ns": json_enc as u64, "json_decode_ns": json_dec as u64, "cbor_encode_ns": cbor_enc as u64, "cbor_decode_ns": cbor_dec as u64, "cell_put_ns": put as u64, "cell_get_ns": get as u64 })
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().map(String::as_str) == Some("reader") { return reader(&a[1..]); }
    let which = a.first().cloned().unwrap_or_else(|| "all".into());
    let on = |w: &str| which == "all" || which == w;
    println!("# shm_bench: ring {RING} bytes, release build, two processes");
    if on("codec") { for (size, it) in [(16, 200_000u32), (1024, 100_000), (65_536, 3_000)] { println!("codec {}", codec(size, it)); } }
    if on("lat") { for size in [16, 1024, 65_536] { for kind in ["cells", "events"] { println!("lat {kind} size={size} {}", lat(kind, size, 3_000, 2_000)); } } }
    if on("thr") { for (size, n) in [(16, 300_000u64), (1024, 100_000), (65_536, 3_000)] { for kind in ["cells", "events"] { println!("thr {kind} size={size} {}", thr(kind, size, n, 64)); } } }
    if on("burst") { for mode in ["cells", "events", "events-coalesced"] { println!("burst {mode} {}", burst(mode, 10_000, 300, 1)); } }
}
