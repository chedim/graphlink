//! Git as entities of the fs peer (docs/git-and-diff.md): real repositories made with the host's `git` under a temporary root, a local bare repository as the remote.
mod common;
use common::*;
use graphlink_core::frame::Op;
use graphlink_core::link::Event;
use graphlink_fs::bridge::Bridge;
use serde_json::{json, Value as J};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static N: AtomicUsize = AtomicUsize::new(0);

/// A folder of its own (the peer's root), removed when the test ends; the remotes live beside it, outside the root.
struct Dir(PathBuf);
impl Dir {
    fn new() -> Dir {
        let p = std::env::temp_dir().join(format!("gl-fs-git-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(p.join("root")).unwrap();
        Dir(p)
    }
    fn root(&self) -> PathBuf { self.0.join("root") }
}
impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

fn ident() {
    for (k, v) in [("GIT_AUTHOR_NAME", "Tess Ter"), ("GIT_AUTHOR_EMAIL", "tess@example.org"), ("GIT_COMMITTER_NAME", "Tess Ter"), ("GIT_COMMITTER_EMAIL", "tess@example.org"), ("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")] { std::env::set_var(k, v); }
}
fn git(dir: &Path, args: &[&str]) -> String { git_at(dir, args, None) }
fn git_at(dir: &Path, args: &[&str], date: Option<&str>) -> String {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(args);
    if let Some(d) = date { c.env("GIT_AUTHOR_DATE", d).env("GIT_COMMITTER_DATE", d); }
    let o = c.output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
/// A repository `name` under the root, on branch main with one commit of `a.txt` (two lines).
fn repo(d: &Dir, name: &str) -> PathBuf {
    ident();
    let p = d.root().join(name);
    std::fs::create_dir_all(&p).unwrap();
    git(&p, &["init", "-q", "-b", "main"]);
    std::fs::write(p.join("a.txt"), "one\ntwo\n").unwrap();
    git(&p, &["add", "a.txt"]);
    git_at(&p, &["commit", "-q", "-m", "first"], Some("2020-01-01T00:00:00Z"));
    p
}
fn bare(d: &Dir, name: &str) -> PathBuf {
    ident();
    let p = d.0.join(name);
    std::fs::create_dir_all(&p).unwrap();
    git(&p, &["init", "-q", "--bare", "-b", "main"]);
    p
}

fn rig(tag: &str, d: &Dir) -> (FakeSeat, Bridge) {
    ident();
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS, d.root());
    for _ in 0..30 { b.tick(1_000.0).unwrap(); seat.pump(); }
    (seat, b)
}
fn spin(seat: &mut FakeSeat, b: &mut Bridge, n: usize) { for _ in 0..n { b.tick(1_000.0).unwrap(); seat.pump(); std::thread::sleep(Duration::from_millis(10)); } }
fn until(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str, ok: impl Fn(&J) -> bool) -> J {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if let Some(v) = seat.cell(eid, prop) { if ok(&v) { return v; } }
        assert!(Instant::now() < end, "{eid}.{prop} never was right: {:?}", seat.cell(eid, prop));
        std::thread::sleep(Duration::from_millis(15));
    }
}
fn is(want: J) -> impl Fn(&J) -> bool { move |v| *v == want }
fn nonempty(v: &J) -> bool { v.as_str().map_or(false, |s| !s.is_empty()) }
fn gone(seat: &mut FakeSeat, b: &mut Bridge, eid: &str, prop: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        b.tick(1_000.0).unwrap(); seat.pump();
        if seat.cell(eid, prop).map_or(true, |v| v.is_null()) { return; }
        assert!(Instant::now() < end, "{eid}.{prop} never went: {:?}", seat.cell(eid, prop));
        std::thread::sleep(Duration::from_millis(15));
    }
}
fn create(seat: &mut FakeSeat, wid: &str, eid: &str, props: J) { seat.write(wid, eid, "", json!({"props": props})); }
fn refusal(seat: &FakeSeat, wid: &str) -> Option<Option<String>> { seat.events.iter().find_map(|e| if let Event::Op(Op::Res { wid: w, refused }) = e { (w == wid).then(|| refused.clone()) } else { None }) }
fn open(seat: &mut FakeSeat, b: &mut Bridge, r: &str, rel: &str) {
    create(seat, &format!("open-{r}"), &format!("fs::Repo:{r}"), json!({"path": rel}));
    until(seat, b, &format!("fs::Repo:{r}"), "state", is(json!("ready")));
}
fn sha(p: &Path, rev: &str) -> String { git(p, &["rev-parse", rev]) }
fn cid(r: &str, s: &str) -> J { json!(format!("fs::Commit:{r}:{s}")) }

#[test]
fn a_repository_is_opened_by_its_path_and_its_refs_and_tips_are_entities() {
    let d = Dir::new(); let p = repo(&d, "w"); let c1 = sha(&p, "HEAD");
    git(&p, &["tag", "v1"]);
    let (mut seat, mut b) = rig("git-open", &d);
    open(&mut seat, &mut b, "r", "w");
    assert_eq!(seat.cell("fs::Repo:r", "path"), Some(json!("w")));
    assert_eq!(seat.cell("fs::Repo:r", "bare"), Some(json!(false)));
    assert_eq!(seat.cell("fs::Repo:r", "head"), Some(json!("fs::Ref:r:heads/main")));
    until(&mut seat, &mut b, "fs::Ref:r:heads/main", "target", is(cid("r", &c1)));
    assert_eq!(seat.cell("fs::Ref:r:heads/main", "kind"), Some(json!("branch")));
    until(&mut seat, &mut b, "fs::Ref:r:tags/v1", "kind", is(json!("tag")));
    let c = format!("fs::Commit:r:{c1}");
    until(&mut seat, &mut b, &c, "message", is(json!("first")));
    assert_eq!(seat.cell(&c, "author"), Some(json!("Tess Ter <tess@example.org>")));
    assert_eq!(seat.cell(&c, "time"), Some(json!(1577836800)));
    assert_eq!(seat.cell(&c, "parents"), Some(json!([])));
    assert_eq!(seat.cell(&c, "tree"), Some(json!(format!("fs::Tree:r:{}", sha(&p, "HEAD^{tree}")))));
}

#[test]
fn a_path_that_is_no_repository_is_absent_with_the_reason_and_a_url_clones_it() {
    let d = Dir::new(); let origin = bare(&d, "origin.git"); let p = repo(&d, "w");
    git(&p, &["push", "-q", &origin.to_string_lossy(), "main"]);
    let (mut seat, mut b) = rig("git-clone", &d);
    seat.write("w1", "fs::Repo:c", "path", json!("clone"));
    until(&mut seat, &mut b, "fs::Repo:c", "state", is(json!("absent")));
    assert!(nonempty(&seat.cell("fs::Repo:c", "error").unwrap()), "the reason is on the entity");
    assert_eq!(refusal(&seat, "w1"), Some(None), "the write itself was accepted");
    seat.write("w2", "fs::Repo:c", "url", json!(origin.to_string_lossy()));
    until(&mut seat, &mut b, "fs::Repo:c", "state", is(json!("ready")));
    assert!(d.root().join("clone/a.txt").exists(), "cloned to the path");
    assert_eq!(seat.cell("fs::Repo:c", "url"), Some(json!(origin.to_string_lossy())));
    until(&mut seat, &mut b, "fs::Ref:c:remotes/origin/main", "kind", is(json!("remote")));
    create(&mut seat, "w3", "fs::Repo:c2", json!({"path": "clone2", "url": origin.to_string_lossy()}));
    until(&mut seat, &mut b, "fs::Repo:c2", "state", is(json!("ready")));
    // the root is the peer's: a path outside it is refused
    seat.write("w4", "fs::Repo:o", "path", json!("../elsewhere"));
    seat.write("w5", "fs::Repo:o2", "path", json!("/tmp"));
    spin(&mut seat, &mut b, 5);
    assert!(matches!(refusal(&seat, "w4"), Some(Some(_))) && matches!(refusal(&seat, "w5"), Some(Some(_))));
}

#[test]
fn trees_and_blobs_and_old_commits_are_read_when_they_are_asked_for() {
    let d = Dir::new(); let p = repo(&d, "w");
    std::fs::create_dir_all(p.join("sub")).unwrap();
    std::fs::write(p.join("sub/b.bin"), [0u8, 1, 2, 0]).unwrap();
    git(&p, &["add", "."]);
    git_at(&p, &["commit", "-q", "-m", "second"], Some("2021-01-01T00:00:00Z"));
    let (c2, c1, tree, blob_a) = (sha(&p, "HEAD"), sha(&p, "HEAD~1"), sha(&p, "HEAD^{tree}"), sha(&p, "HEAD:a.txt"));
    let (sub, bin) = (sha(&p, "HEAD:sub"), sha(&p, "HEAD:sub/b.bin"));
    let (mut seat, mut b) = rig("git-lazy", &d);
    open(&mut seat, &mut b, "r", "w");
    until(&mut seat, &mut b, &format!("fs::Commit:r:{c2}"), "message", is(json!("second")));
    spin(&mut seat, &mut b, 10);
    assert!(seat.cell(&format!("fs::Tree:r:{tree}"), "entries").is_none() && seat.cell(&format!("fs::Blob:r:{blob_a}"), "text").is_none() && seat.cell(&format!("fs::Commit:r:{c1}"), "message").is_none(), "nothing but the tips is read until it is asked for");
    assert_eq!(seat.cell(&format!("fs::Commit:r:{c2}"), "parents"), Some(json!([format!("fs::Commit:r:{c1}")])));
    create(&mut seat, "q1", &format!("fs::Commit:r:{c1}"), json!({}));
    until(&mut seat, &mut b, &format!("fs::Commit:r:{c1}"), "message", is(json!("first")));
    create(&mut seat, "q2", &format!("fs::Tree:r:{tree}"), json!({}));
    let e = until(&mut seat, &mut b, &format!("fs::Tree:r:{tree}"), "entries", |v| v.is_array());
    assert_eq!(e, json!([
        {"name": "a.txt", "mode": "100644", "id": format!("fs::Blob:r:{blob_a}")},
        {"name": "sub", "mode": "040000", "id": format!("fs::Tree:r:{sub}")},
    ]));
    create(&mut seat, "q3", &format!("fs::Blob:r:{blob_a}"), json!({}));
    until(&mut seat, &mut b, &format!("fs::Blob:r:{blob_a}"), "text", is(json!("one\ntwo\n")));
    assert_eq!((seat.cell(&format!("fs::Blob:r:{blob_a}"), "size"), seat.cell(&format!("fs::Blob:r:{blob_a}"), "binary")), (Some(json!(8)), Some(json!(false))));
    create(&mut seat, "q4", &format!("fs::Blob:r:{bin}"), json!({}));
    until(&mut seat, &mut b, &format!("fs::Blob:r:{bin}"), "binary", is(json!(true)));
    assert!(seat.cell(&format!("fs::Blob:r:{bin}"), "text").is_none(), "a binary blob has no text");
    seat.write("q5", &format!("fs::Commit:r:{c1}"), "", J::Null);
    gone(&mut seat, &mut b, &format!("fs::Commit:r:{c1}"), "message");
}

#[test]
fn the_working_tree_is_staged_and_committed_through_work() {
    let d = Dir::new(); let p = repo(&d, "w"); let c1 = sha(&p, "HEAD");
    let (mut seat, mut b) = rig("git-work", &d);
    open(&mut seat, &mut b, "r", "w");
    std::fs::write(p.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(p.join("n.txt"), "new\n").unwrap();
    let ch = until(&mut seat, &mut b, "fs::Work:r", "changes", |v| v.as_array().map_or(false, |a| a.len() == 2));
    assert_eq!(ch, json!([{"path": "a.txt", "state": "modified"}, {"path": "n.txt", "state": "untracked"}]));
    seat.write("w0", "fs::Work:r", "commit", json!("empty"));
    until(&mut seat, &mut b, "fs::Work:r", "error", nonempty);
    assert_eq!(sha(&p, "HEAD"), c1, "nothing was committed");
    seat.write("w1", "fs::Work:r", "stage", json!(["a.txt"]));
    until(&mut seat, &mut b, "fs::Work:r", "staged", is(json!(["a.txt"])));
    seat.write("w2", "fs::Work:r", "commit", json!("second"));
    let made = until(&mut seat, &mut b, "fs::Work:r", "made", |v| v.is_string());
    let c2 = sha(&p, "HEAD");
    assert_eq!(made, cid("r", &c2));
    until(&mut seat, &mut b, &format!("fs::Commit:r:{c2}"), "message", is(json!("second")));
    assert_eq!(seat.cell(&format!("fs::Commit:r:{c2}"), "parents"), Some(json!([format!("fs::Commit:r:{c1}")])));
    until(&mut seat, &mut b, "fs::Work:r", "changes", is(json!([{"path": "n.txt", "state": "untracked"}])));
    until(&mut seat, &mut b, "fs::Work:r", "error", is(json!("")));
    until(&mut seat, &mut b, "fs::Ref:r:heads/main", "target", is(cid("r", &c2)));
}

#[test]
fn a_branch_is_made_moved_anywhere_and_deleted_and_git_refusals_are_on_the_entity() {
    let d = Dir::new(); let p = repo(&d, "w"); let c1 = sha(&p, "HEAD");
    git(&p, &["checkout", "-q", "-b", "side"]);
    std::fs::write(p.join("s.txt"), "s\n").unwrap();
    git(&p, &["add", "s.txt"]); git_at(&p, &["commit", "-q", "-m", "side"], Some("2021-01-01T00:00:00Z"));
    let c2 = sha(&p, "HEAD");
    git(&p, &["checkout", "-q", "main"]);
    let (mut seat, mut b) = rig("git-ref", &d);
    open(&mut seat, &mut b, "r", "w");
    seat.write("w1", "fs::Ref:r:heads/feat", "target", cid("r", &c1));
    until(&mut seat, &mut b, "fs::Ref:r:heads/feat", "target", is(cid("r", &c1)));
    assert_eq!(git(&p, &["rev-parse", "feat"]), c1);
    seat.write("w2", "fs::Ref:r:heads/feat", "target", cid("r", &c2));
    until(&mut seat, &mut b, "fs::Ref:r:heads/feat", "target", is(cid("r", &c2)));
    seat.write("w3", "fs::Ref:r:heads/feat", "target", cid("r", &c1));
    until(&mut seat, &mut b, "fs::Ref:r:heads/feat", "target", is(cid("r", &c1)));
    assert_eq!(git(&p, &["rev-parse", "feat"]), c1, "a branch moves backward too");
    // the branch HEAD is on moves with its working tree (git reset --keep): a dirty file that the move would overwrite is git's refusal and nothing moves
    std::fs::write(p.join("s.txt"), "mine\n").unwrap();
    seat.write("w4", "fs::Ref:r:heads/main", "target", cid("r", &c2));
    until(&mut seat, &mut b, "fs::Ref:r:heads/main", "error", nonempty);
    assert_eq!(sha(&p, "main"), c1, "a refused move changes nothing");
    std::fs::remove_file(p.join("s.txt")).unwrap();
    seat.write("w4b", "fs::Ref:r:heads/main", "target", cid("r", &c2));
    until(&mut seat, &mut b, "fs::Ref:r:heads/main", "target", is(cid("r", &c2)));
    assert_eq!(sha(&p, "main"), c2);
    assert!(p.join("s.txt").exists(), "the working tree moved with the branch");
    seat.write("w5", "fs::Ref:r:heads/main", "", J::Null);
    spin(&mut seat, &mut b, 30);
    assert_eq!(sha(&p, "main"), c2, "the branch HEAD is on is not deleted");
    seat.write("w6", "fs::Ref:r:remotes/origin/x", "target", cid("r", &c1));
    seat.write("w7", "fs::Ref:r:heads/feat", "", J::Null);
    gone(&mut seat, &mut b, "fs::Ref:r:heads/feat", "kind");
    assert!(!git(&p, &["branch", "--list", "feat"]).contains("feat"));
    assert!(git(&p, &["branch", "--list", "main"]).contains("main"));
    spin(&mut seat, &mut b, 3);
    assert!(matches!(refusal(&seat, "w6"), Some(Some(_))), "{:?}", refusal(&seat, "w6"));
}

#[test]
fn time_is_at_history_and_change_entities() {
    let d = Dir::new(); let p = repo(&d, "w"); let c1 = sha(&p, "HEAD");
    std::fs::write(p.join("a.txt"), "one\nTWO\nthree\n").unwrap();
    std::fs::write(p.join("b.txt"), "b\n").unwrap();
    git(&p, &["add", "."]); git_at(&p, &["commit", "-q", "-m", "second"], Some("2021-01-01T00:00:00Z"));
    let c2 = sha(&p, "HEAD");
    std::fs::write(p.join("b.txt"), "b2\n").unwrap();
    git(&p, &["add", "."]); git_at(&p, &["commit", "-q", "-m", "third"], Some("2022-01-01T00:00:00Z"));
    let c3 = sha(&p, "HEAD");
    let (mut seat, mut b) = rig("git-time", &d);
    open(&mut seat, &mut b, "r", "w");
    create(&mut seat, "t1", "fs::At:r:2021-06-01T00:00:00Z", json!({}));
    until(&mut seat, &mut b, "fs::At:r:2021-06-01T00:00:00Z", "commit", is(cid("r", &c2)));
    assert_eq!(seat.cell("fs::At:r:2021-06-01T00:00:00Z", "tree"), Some(json!(format!("fs::Tree:r:{}", sha(&p, &format!("{c2}^{{tree}}"))))));
    create(&mut seat, "t2", "fs::At:r:HEAD~1", json!({}));
    until(&mut seat, &mut b, "fs::At:r:HEAD~1", "commit", is(cid("r", &c2)));
    create(&mut seat, "t3", &format!("fs::At:r:{c1}"), json!({}));
    until(&mut seat, &mut b, &format!("fs::At:r:{c1}"), "commit", is(cid("r", &c1)));
    create(&mut seat, "t4", "fs::At:r:2019-01-01T00:00:00Z", json!({}));
    until(&mut seat, &mut b, "fs::At:r:2019-01-01T00:00:00Z", "error", nonempty);
    until(&mut seat, &mut b, &format!("fs::Commit:r:{c2}"), "message", is(json!("second")));
    create(&mut seat, "h1", "fs::History:r:b.txt", json!({}));
    until(&mut seat, &mut b, "fs::History:r:b.txt", "commits", is(json!([format!("fs::Commit:r:{c3}"), format!("fs::Commit:r:{c2}")])));
    seat.write("h2", "fs::History:r:b.txt", "to", json!("2021-06-01T00:00:00Z"));
    until(&mut seat, &mut b, "fs::History:r:b.txt", "commits", is(json!([format!("fs::Commit:r:{c2}")])));
    let key = format!("fs::Change:r:{c1}:{c2}");
    create(&mut seat, "c1", &key, json!({}));
    until(&mut seat, &mut b, &key, "files", is(json!([{"path": "a.txt", "state": "modified"}, {"path": "b.txt", "state": "added"}])));
    let diff = until(&mut seat, &mut b, &key, "diff", |v| v.is_array());
    assert_eq!(diff, json!([
        {"path": "a.txt", "binary": false, "hunks": [{"left_line": 2, "right_line": 2, "removed": ["two"], "added": ["TWO", "three"]}]},
        {"path": "b.txt", "binary": false, "hunks": [{"left_line": 1, "right_line": 1, "removed": [], "added": ["b"]}]},
    ]));
    create(&mut seat, "c2", "fs::Change:r:HEAD~1:HEAD", json!({}));
    until(&mut seat, &mut b, "fs::Change:r:HEAD~1:HEAD", "files", is(json!([{"path": "b.txt", "state": "modified"}])));
}

#[test]
fn a_remote_pushes_and_fetches_through_the_hosts_git_and_refusals_are_on_the_entity() {
    let d = Dir::new(); let origin = bare(&d, "origin.git"); let p = repo(&d, "w");
    git(&p, &["remote", "add", "origin", &origin.to_string_lossy()]);
    let (mut seat, mut b) = rig("git-remote", &d);
    open(&mut seat, &mut b, "r", "w");
    until(&mut seat, &mut b, "fs::Remote:r:origin", "url", is(json!(origin.to_string_lossy())));
    seat.write("p1", "fs::Remote:r:origin", "push", json!("fs::Ref:r:heads/main"));
    let r = until(&mut seat, &mut b, "fs::Remote:r:origin", "pushed", |v| v.is_object());
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(git(&origin, &["rev-parse", "main"]), sha(&p, "main"));
    let other = d.0.join("other");
    git(&d.0, &["clone", "-q", &origin.to_string_lossy(), &other.to_string_lossy()]);
    std::fs::write(other.join("o.txt"), "o\n").unwrap();
    git(&other, &["add", "."]); git_at(&other, &["commit", "-q", "-m", "theirs"], Some("2021-01-01T00:00:00Z"));
    git(&other, &["push", "-q", "origin", "main"]);
    std::fs::write(p.join("m.txt"), "m\n").unwrap();
    seat.write("s1", "fs::Work:r", "stage", json!(["m.txt"]));
    seat.write("s2", "fs::Work:r", "commit", json!("mine"));
    until(&mut seat, &mut b, "fs::Work:r", "made", |v| v.is_string());
    seat.write("p2", "fs::Remote:r:origin", "push", json!("fs::Ref:r:heads/main"));
    let r = until(&mut seat, &mut b, "fs::Remote:r:origin", "pushed", |v| v["ok"] == json!(false));
    assert!(nonempty(&r["message"]), "git's own words: {r}");
    assert_ne!(git(&origin, &["rev-parse", "main"]), sha(&p, "main"), "the refused push changed nothing");
    seat.write("f1", "fs::Remote:r:origin", "fetch", json!(true));
    let f = until(&mut seat, &mut b, "fs::Remote:r:origin", "fetched", |v| v.is_object());
    assert_eq!(f["ok"], json!(true), "{f}");
    until(&mut seat, &mut b, "fs::Ref:r:remotes/origin/main", "target", is(cid("r", &git(&origin, &["rev-parse", "main"]))));
    seat.write("p3", "fs::Remote:r:origin", "push", json!({"ref": "fs::Ref:r:heads/main", "force": true}));
    until(&mut seat, &mut b, "fs::Remote:r:origin", "pushed", |v| v["ok"] == json!(true) && v["ref"] == json!("fs::Ref:r:heads/main"));
    assert_eq!(git(&origin, &["rev-parse", "main"]), sha(&p, "main"));
    seat.write("u1", "fs::Remote:r:second", "url", json!(origin.to_string_lossy()));
    until(&mut seat, &mut b, "fs::Remote:r:second", "url", is(json!(origin.to_string_lossy())));
    assert!(git(&p, &["remote"]).contains("second"));
}

#[test]
fn a_long_push_does_not_hold_the_peers_turn() {
    let d = Dir::new(); let origin = bare(&d, "origin.git"); let p = repo(&d, "w");
    git(&p, &["remote", "add", "origin", &origin.to_string_lossy()]);
    let hook = origin.join("hooks/pre-receive");
    std::fs::write(&hook, "#!/bin/sh\nsleep 2\n").unwrap();
    Command::new("chmod").arg("+x").arg(&hook).status().unwrap();
    let (mut seat, mut b) = rig("git-slow", &d);
    open(&mut seat, &mut b, "r", "w");
    seat.write("p1", "fs::Remote:r:origin", "push", json!("fs::Ref:r:heads/main"));
    let t = Instant::now();
    for _ in 0..20 { b.tick(1_000.0).unwrap(); seat.pump(); }
    assert!(t.elapsed() < Duration::from_millis(1500), "twenty turns took {:?} while the hook sleeps", t.elapsed());
    assert!(seat.cell("fs::Remote:r:origin", "pushed").is_none(), "git is still at it");
    let r = until(&mut seat, &mut b, "fs::Remote:r:origin", "pushed", |v| v.is_object());
    assert_eq!(r["ok"], json!(true));
}

#[test]
fn what_is_not_a_write_is_refused_and_a_deleted_repo_is_forgotten_not_removed() {
    let d = Dir::new(); let p = repo(&d, "w"); let c1 = sha(&p, "HEAD");
    let (mut seat, mut b) = rig("git-refuse", &d);
    open(&mut seat, &mut b, "r", "w");
    seat.write("x1", &format!("fs::Commit:r:{c1}"), "message", json!("rewritten"));
    seat.write("x2", "fs::Work:r", "commit", json!(5));
    seat.write("x3", "fs::Repo:bad:name", "path", json!("w"));
    seat.write("x4", "fs::Remote:nope", "fetch", json!(true));
    seat.write("x6", "fs::Work:nobody", "stage", json!(["a"]));
    spin(&mut seat, &mut b, 15);
    for w in ["x1", "x2", "x3", "x4"] { assert!(matches!(refusal(&seat, w), Some(Some(_))), "{w}: {:?}", refusal(&seat, w)); }
    assert!(matches!(refusal(&seat, "x6"), Some(Some(why)) if why.contains("nobody")), "{:?}", refusal(&seat, "x6"));
    seat.write("x7", "fs::Repo:r", "", J::Null);
    gone(&mut seat, &mut b, "fs::Repo:r", "state");
    assert!(p.join("a.txt").exists() && p.join(".git").exists(), "nothing on the disk was removed");
}

#[test]
fn the_peer_says_what_the_git_classes_are_on_its_about_entity() {
    let d = Dir::new();
    let (mut seat, mut b) = rig("git-about", &d);
    spin(&mut seat, &mut b, 5);
    let t = seat.cell("fs::About:main", "text").and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    for want in ["fs::Repo:", "path", "url", "fs::Ref:", "fs::Commit:", "fs::Tree:", "fs::Blob:", "fs::Work:", "stage", "commit", "fs::At:", "fs::History:", "fs::Change:", "fs::Remote:", "push", "fetch", "force", ":edit:", ":read:", "replacements", "lines"] { assert!(t.contains(want), "the help names {want:?}: {t}"); }
}

#[test]
fn a_commit_a_branch_switch_and_an_edit_made_on_the_disk_change_the_entities_without_a_write_from_the_seat() {
    let d = Dir::new(); let p = repo(&d, "f"); let c1 = sha(&p, "HEAD");
    let (mut seat, mut b) = rig("git-follow", &d);
    open(&mut seat, &mut b, "r", "f");
    create(&mut seat, "at", "fs::At:r:HEAD", json!({}));
    until(&mut seat, &mut b, "fs::At:r:HEAD", "commit", is(cid("r", &c1)));
    // an edit on the disk
    std::fs::write(p.join("a.txt"), "one\nTWO\n").unwrap();
    until(&mut seat, &mut b, "fs::Work:r", "changes", is(json!([{"path": "a.txt", "state": "modified"}])));
    // a commit on the disk
    git(&p, &["commit", "-q", "-a", "-m", "second"]);
    let c2 = sha(&p, "HEAD");
    until(&mut seat, &mut b, "fs::Ref:r:heads/main", "target", is(cid("r", &c2)));
    until(&mut seat, &mut b, "fs::Work:r", "changes", is(json!([])));
    until(&mut seat, &mut b, "fs::At:r:HEAD", "commit", is(cid("r", &c2)));
    // a branch switch on the disk
    git(&p, &["switch", "-q", "-c", "other"]);
    until(&mut seat, &mut b, "fs::Repo:r", "head", is(json!("fs::Ref:r:heads/other")));
    until(&mut seat, &mut b, "fs::Ref:r:heads/other", "target", is(cid("r", &c2)));
}

#[test]
fn a_quiet_repository_causes_no_git_runs() {
    let d = Dir::new(); let _p = repo(&d, "q");
    let (mut seat, mut b) = rig("git-quiet", &d);
    open(&mut seat, &mut b, "r", "q");
    spin(&mut seat, &mut b, 100);
    let before = b.git_runs();
    assert!(before > 0, "the repository was read once");
    spin(&mut seat, &mut b, 100);
    assert_eq!(b.git_runs(), before, "no event on the disk, no git");
}
