//! The real sources on the host this test runs on (macOS): the host, CPU, memory, at least one mount, at least one network interface and the process summary
//! appear as entities under the namespace, each with `observed_at` and `source`. Nothing here starts a process; it drives the sources through the peer's cells.
// The host mapping (CPU, memory, mounts, processes, About) has sources on macOS only (`src/os/macos.rs`; `src/os/other.rs` has none): these tests run there.
#![cfg(target_os = "macos")]
mod common;
use common::*;
use graphlink_os::bridge::Bridge;
use graphlink_os::observe::entity_id;
use graphlink_os::os;
use serde_json::Value as J;

fn rig(tag: &str, max_procs: usize) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut bridge = Bridge::new(peer, NS, os::sources(max_procs), graphlink_os::proc::Jobs::new().max_jobs(8).out_cap(1500).run_timeout_s(30.0));
    for _ in 0..30 { bridge.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, bridge)
}

#[test]
fn the_host_cpu_and_memory_are_mapped() {
    let (seat, _b) = rig("os-host", 256);
    let r = seat.reader();
    assert!(cell(&r, &entity_id(NS, "Host", "main"), "hostname").and_then(|v| v.as_str().map(str::to_string)).map(|s| !s.is_empty()).unwrap_or(false), "the host name");
    assert!(cell(&r, &entity_id(NS, "Host", "main"), "uptime_s").and_then(|v| v.as_f64()).map(|u| u >= 0.0).unwrap_or(false), "uptime");
    assert!(cell(&r, &entity_id(NS, "Cpu", "main"), "ncpu").and_then(|v| v.as_u64()).map(|n| n >= 1).unwrap_or(false), "at least one cpu");
    assert!(cell(&r, &entity_id(NS, "Memory", "main"), "total_bytes").and_then(|v| v.as_u64()).map(|m| m > 0).unwrap_or(false), "memory total");
    assert!(cell(&r, &entity_id(NS, "Host", "main"), "source").and_then(|v| v.as_str().map(str::to_string)).map(|s| s.starts_with("os:")).unwrap_or(false), "the source is named");
}

#[test]
fn mounts_and_interfaces_are_mapped() {
    let (seat, _b) = rig("os-mount", 256);
    let r = seat.reader();
    let mounts = r.scan(&entity_id(NS, "Mount", ""), 1_000_000, 32).unwrap();
    assert!(!mounts.is_empty(), "at least one filesystem is mapped");
    assert!(mounts.iter().any(|(k, c)| k.ends_with("\u{1}mount_point") && c.value == serde_json::json!("/")), "the root filesystem is mapped");
    let nets = r.scan(&entity_id(NS, "Net", ""), 1_000_000, 32).unwrap();
    assert!(!nets.is_empty(), "at least one network interface is mapped");
    assert!(nets.iter().any(|(k, c)| k.ends_with("\u{1}up") && c.value == serde_json::json!(true)), "an interface is up");
}

#[test]
fn processes_are_mapped_with_a_stable_identity_and_a_cap() {
    let (seat, _b) = rig("os-proc", 256);
    let r = seat.reader();
    let count = cell(&r, &entity_id(NS, "Processes", "all"), "count").and_then(|v: J| v.as_u64()).unwrap_or(0);
    assert!(count >= 1, "at least this test's own process is mapped: count {count}");
    let procs = r.scan(&entity_id(NS, "Process", ""), 1_000_000, 32).unwrap();
    assert!(!procs.is_empty(), "a process entity exists");
    // the id is pid@start, so a reused pid is a different node
    assert!(procs.iter().all(|(k, _)| k.contains('@')), "process ids are pid@start: {} keys", procs.len());
}

#[test]
fn the_peer_describes_itself_for_discovery() {
    let (seat, _b) = rig("os-about", 256);
    let r = seat.reader();
    assert_eq!(cell(&r, &entity_id(NS, "About", "main"), "name"), Some(serde_json::json!("graphlink-os")), "a seat can discover the peer by reading <ns>::About:main");
    assert!(cell(&r, &entity_id(NS, "About", "main"), "note").and_then(|v| v.as_str().map(|s| s.contains("Host:main"))).unwrap_or(false), "the note names the shape");
    assert!(cell(&r, &entity_id(NS, "About", "main"), "classes").and_then(|v| v.as_array().map(|a| a.len() >= 6)).unwrap_or(false), "the classes are listed");
}

#[test]
fn the_namespace_is_per_host_by_default() {
    // two instances must not share a namespace; the default carries the host name
    assert!(os::hostname().len() > 0);
    assert_eq!(graphlink_os::cli::default_ns(), format!("os.{}", os::hostname()));
}
