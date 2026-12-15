//! THE FILESYSTEM SOURCE: project configured roots as `File:`/`Dir:` entities onto the seat, read-only, diffed by the bridge (only what changed is published, what is gone
//! is retired). A root is `<path>` or `<path>:<depth>` (depth default 2). The walk is bounded by `MAX_NODES`, so a huge tree is capped, never a stall. This is the seat's
//! "real objects are the data" source for files (`docs/field-as-derivation.md`): packs read `os::File`/`os::Dir` instead of a stored `File` row.
use crate::observe::{entity_id, failed, health, Node, Source};
use std::path::{Path, PathBuf};

/// The most nodes one turn publishes across all roots (a walk is bounded: a big tree is capped, never a stall).
const MAX_NODES: usize = 1000;

pub struct Fs {
    roots: Vec<(PathBuf, usize)>,
}

impl Fs {
    pub fn new(roots: Vec<(PathBuf, usize)>) -> Fs { Fs { roots } }
    /// `<path>[:<depth>]`: a trailing `:<digits>` is the walk depth (default 2); any other colon is part of the path.
    pub fn parse_root(s: &str) -> Result<(PathBuf, usize), String> {
        let (path, depth) = match s.rsplit_once(':') {
            Some((p, d)) if !p.is_empty() && !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) => (p, d.parse::<usize>().map_err(|_| format!("--fs-root: {s:?}: the depth is not a number"))?),
            _ => (s, 2),
        };
        if path.is_empty() { return Err(format!("--fs-root: {s:?} names no path")); }
        Ok((PathBuf::from(path), depth))
    }
    fn push(path: &Path, depth_left: usize, ns: &str, now: f64, out: &mut Vec<Node>, walked: &mut usize) {
        if *walked >= MAX_NODES { return; }
        let Ok(md) = std::fs::symlink_metadata(path) else { return };
        *walked += 1;
        let is_dir = md.is_dir();
        let p = path.to_string_lossy().to_string();
        let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        out.push(Node::new(entity_id(ns, if is_dir { "Dir" } else { "File" }, &p)).set("path", p).set("dir", is_dir).set("size", md.len()).set("mtime", mtime).meta("os:fs", now));
        if is_dir && depth_left > 0 {
            if let Ok(rd) = std::fs::read_dir(path) {
                let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
                entries.sort();
                for e in entries { if *walked >= MAX_NODES { break; } Self::push(&e, depth_left - 1, ns, now, out, walked); }
            }
        }
    }
}

impl Source for Fs {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        let mut walked = 0usize;
        let mut errs: Vec<String> = Vec::new();
        for (root, depth) in &self.roots {
            if !root.exists() { errs.push(format!("{}: no such path", root.display())); continue; }
            Self::push(root, *depth, ns, now, out, &mut walked);
        }
        if errs.is_empty() { out.push(health(ns, "fs", now)); } else { out.push(failed(ns, "fs", now, &errs.join("; "))); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_root_is_path_and_optional_depth() {
        assert_eq!(Fs::parse_root("/tmp/x").unwrap(), (PathBuf::from("/tmp/x"), 2));
        assert_eq!(Fs::parse_root("/tmp/x:0").unwrap(), (PathBuf::from("/tmp/x"), 0));
        assert_eq!(Fs::parse_root("/tmp/a:b").unwrap(), (PathBuf::from("/tmp/a:b"), 2), "a non-numeric suffix is part of the path");
        assert!(Fs::parse_root("").is_err(), "an empty path is refused");
        assert_eq!(Fs::parse_root(":3").unwrap(), (PathBuf::from(":3"), 2), "a leading colon is part of the path");
    }

    #[test]
    fn it_projects_a_dir_and_its_files_as_nodes_and_reports_health() {
        let root = std::env::temp_dir().join(format!("gl-fs-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        std::fs::write(root.join("sub").join("b.txt"), b"world!").unwrap();
        let mut fs = Fs::new(vec![(root.clone(), 2usize)]);
        let mut out = Vec::new();
        fs.observe("os", 1.0, &mut out);
        let eids: Vec<&str> = out.iter().map(|n| n.eid.as_str()).collect();
        let files: Vec<&&str> = eids.iter().filter(|e| e.contains("::File:")).collect();
        assert_eq!(files.len(), 2, "two files projected: {eids:?}");
        assert_eq!(eids.iter().filter(|e| e.contains("::Dir:")).count(), 2, "the root and sub are Dir nodes: {eids:?}");
        assert!(eids.iter().any(|e| e.ends_with("::Source:fs")), "a health Source:fs node is published: {eids:?}");
        let a = out.iter().find(|n| n.eid.contains("::File:") && n.eid.ends_with("a.txt")).expect("a.txt node");
        assert!(a.props.iter().any(|(k, v)| k == "size" && v.as_u64() == Some(5)), "size is set: {:?}", a.props);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_missing_root_is_reported_not_silent() {
        let mut fs = Fs::new(vec![(PathBuf::from("/no/such/path/gl-fs"), 1usize)]);
        let mut out = Vec::new();
        fs.observe("os", 1.0, &mut out);
        let src = out.iter().find(|n| n.eid.ends_with("::Source:fs")).expect("a Source:fs node");
        assert!(src.props.iter().any(|(k, v)| k == "ok" && v == &serde_json::json!(false)), "reported broken: {:?}", src.props);
    }
}
