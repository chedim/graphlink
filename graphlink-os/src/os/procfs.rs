//! The processes of a host that has a `/proc` (Linux): `Process:<pid>@<start>` and `Processes:all`, the same props the macOS backend publishes (docs/osgraph.md).
//! The reading takes the root of the tree as an argument, so its tests run on any host against a fake tree.
use crate::observe::{self, Node};
use std::path::Path;

/// One process as `/proc/<pid>/stat` and `status` say it. `start` is seconds since the epoch.
struct Seen { pid: u32, ppid: u32, uid: u32, comm: String, start: u64 }

/// `pid (comm) state ppid ... starttime ...`: the comm may hold spaces and parentheses, so the fields are counted from the LAST `)`. Returns (comm, ppid, starttime in clock ticks).
fn parse_stat(text: &str) -> Option<(String, u32, u64)> {
    let (open, close) = (text.find('(')?, text.rfind(')')?);
    let comm = text.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = text.get(close + 1..)?.split_ascii_whitespace().collect();
    // rest[0] is the state (field 3), so ppid is field 4 = rest[1] and starttime is field 22 = rest[19]
    Some((comm, rest.get(1)?.parse().ok()?, rest.get(19)?.parse().ok()?))
}

/// The real uid from the `Uid:` line of `status`.
fn parse_uid(status: &str) -> Option<u32> { status.lines().find_map(|l| l.strip_prefix("Uid:"))?.split_ascii_whitespace().next()?.parse().ok() }

/// The boot time (epoch seconds) from the `btime` line of `/proc/stat`.
fn parse_btime(stat: &str) -> Option<u64> { stat.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok() }

fn read_one(root: &Path, pid: u32, btime: u64, ticks: u64) -> Option<Seen> {
    let dir = root.join(pid.to_string());
    let (comm, ppid, start_ticks) = parse_stat(&std::fs::read_to_string(dir.join("stat")).ok()?)?;
    let uid = parse_uid(&std::fs::read_to_string(dir.join("status")).ok()?)?;
    Some(Seen { pid, ppid, uid, comm, start: btime + start_ticks / ticks.max(1) })
}

/// Observe the processes under `root` (at most `max`, lowest pids first): the nodes, and a failure text when the tree cannot be read. A process that ends while it is read is skipped.
pub fn observe(root: &Path, ns: &str, now: f64, max: usize, ticks: u64, out: &mut Vec<Node>) -> Result<(), String> {
    let btime = std::fs::read_to_string(root.join("stat")).ok().as_deref().and_then(parse_btime).ok_or_else(|| format!("{}: no btime", root.join("stat").display()))?;
    let mut pids: Vec<u32> = std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))?
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).filter(|&p| p > 0).collect();
    pids.sort_unstable();
    let capped = pids.len() > max;
    pids.truncate(max);
    let mut count = 0usize;
    for pid in pids {
        let Some(p) = read_one(root, pid, btime, ticks) else { continue };
        count += 1;
        out.push(Node::new(observe::entity_id(ns, "Process", &format!("{}@{}", p.pid, p.start)))
            .set("pid", p.pid).set("ppid", p.ppid).set("uid", p.uid).set("name", p.comm.clone()).set("comm", p.comm).set("start_time", p.start)
            .meta("os:procfs", now));
    }
    out.push(Node::new(observe::entity_id(ns, "Processes", "all")).set("count", count as u64).set("capped", capped).set("max", max as u64).meta("os:procfs", now));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn proc(root: &Path, pid: u32, stat: &str, uid: u32) {
        let d = root.join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stat"), stat).unwrap();
        std::fs::write(d.join("status"), format!("Name:\tx\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t0\t0\t0\t0\n")).unwrap();
    }
    fn tree(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("os-procfs-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stat"), "cpu  1 2 3\nbtime 1000\nprocesses 9\n").unwrap();
        d
    }
    fn prop(out: &[Node], eid: &str, p: &str) -> serde_json::Value { out.iter().find(|n| n.eid == eid).and_then(|n| n.props.iter().find(|(k, _)| k == p).map(|(_, v)| v.clone())).unwrap_or(serde_json::Value::Null) }

    #[test]
    fn the_processes_of_a_proc_tree_are_entities_keyed_by_pid_and_start() {
        let root = tree("ok");
        // a comm with spaces and a parenthesis: the fields count from the last `)`; starttime 500 ticks at 100 per second is 5 s after boot
        proc(&root, 1, "1 (init) S 0 1 1 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 1 0 500 1 2 3\n", 0);
        proc(&root, 42, "42 (my (odd) prog) R 1 42 42 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 1 0 1250 1 2 3\n", 1000);
        std::fs::create_dir_all(root.join("sys")).unwrap();   // a folder that is not a pid
        let mut out = vec![];
        observe(&root, "os", 9.0, 512, 100, &mut out).unwrap();
        assert_eq!(prop(&out, "os::Process:1@1005", "ppid"), json!(0));
        assert_eq!(prop(&out, "os::Process:1@1005", "name"), json!("init"));
        assert_eq!(prop(&out, "os::Process:42@1012", "comm"), json!("my (odd) prog"));
        assert_eq!(prop(&out, "os::Process:42@1012", "ppid"), json!(1));
        assert_eq!(prop(&out, "os::Process:42@1012", "uid"), json!(1000));
        assert_eq!(prop(&out, "os::Process:42@1012", "start_time"), json!(1012));
        assert_eq!(prop(&out, "os::Processes:all", "count"), json!(2));
        assert_eq!(prop(&out, "os::Processes:all", "capped"), json!(false));
        assert_eq!(prop(&out, "os::Processes:all", "max"), json!(512));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_cap_keeps_the_lowest_pids_and_says_so_and_a_process_that_vanished_is_skipped() {
        let root = tree("cap");
        for pid in [1u32, 2, 3] { proc(&root, pid, &format!("{pid} (p) S 0 1 1 0 -1 0 1 2 3 4 5 6 7 8 20 0 1 0 100 1 2 3\n"), 0); }
        std::fs::create_dir_all(root.join("4")).unwrap();   // ended while it was read: no stat
        let mut out = vec![];
        observe(&root, "os", 9.0, 2, 100, &mut out).unwrap();
        assert_eq!(prop(&out, "os::Processes:all", "count"), json!(2));
        assert_eq!(prop(&out, "os::Processes:all", "capped"), json!(true));
        assert!(out.iter().any(|n| n.eid == "os::Process:2@1001") && !out.iter().any(|n| n.eid.starts_with("os::Process:3@")));
        let mut again = vec![];
        observe(&root, "os", 9.0, 512, 100, &mut again).unwrap();
        assert_eq!(prop(&again, "os::Processes:all", "count"), json!(3), "the empty folder is not a process");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_tree_that_cannot_be_read_is_an_error_not_an_empty_list() {
        let mut out = vec![];
        assert!(observe(Path::new("/no/such/proc"), "os", 1.0, 8, 100, &mut out).is_err());
        assert!(out.is_empty());
    }
}
