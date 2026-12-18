//! The header of a peer pack (docs/c1f-layers.md in the membrane repository, "A peer pack"): what a peer reads of the pack it ships with its binary. The link needs only the lines
//! `PACK`, `NS`, `IMPORT` and `EXPORT`; the rest of the pack (comments, storage lines, getters, setters) is for the seat's VM.
use crate::frame::PackInfo;

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub name: String,
    /// the pack's major version (`1` of `1.2`)
    pub major: u32,
    /// the namespace the peer owns by default (its `--ns` may name another one: several instances of one pack)
    pub ns: Option<String>,
    pub imports: Vec<(String, u32)>,
    /// the classes whose entities the peer shows to the peers that import the pack
    pub exports: Vec<String>,
}

impl Header {
    /// What a `hello` carries.
    pub fn info(&self) -> PackInfo { PackInfo { name: self.name.clone(), major: self.major, imports: self.imports.clone() } }
    /// Does this peer show entities of `class`?
    pub fn exports_class(&self, class: &str) -> bool { self.exports.iter().any(|c| c == class) }
}

fn strip_comment(line: &str) -> &str { line.split_once("--").map_or(line, |(code, _)| code) }

/// The header lines of a pack's text.
pub fn parse_header(text: &str) -> Result<Header, String> {
    let (mut name, mut major, mut ns, mut imports, mut exports): (Option<String>, u32, Option<String>, Vec<(String, u32)>, Vec<String>) = (None, 1, None, vec![], vec![]);
    for (n, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim();
        let mut it = line.split_whitespace();
        match it.next() {
            Some("PACK") => {
                name = Some(it.next().ok_or(format!("line {}: PACK needs a name", n + 1))?.to_string());
                if let Some(v) = it.next() { major = v.split('.').next().and_then(|m| m.parse().ok()).ok_or(format!("line {}: a version is numbers and dots: `{v}`", n + 1))?; }
            }
            Some("NS") => {
                if ns.is_some() { return Err(format!("line {}: NS is given once", n + 1)); }
                ns = Some(it.next().ok_or(format!("line {}: NS needs a namespace (`NS os`)", n + 1))?.to_string());
            }
            Some("IMPORT") => {
                let pack = it.next().ok_or(format!("line {}: IMPORT needs a pack name", n + 1))?;
                let major = match it.next() { Some(m) => m.parse::<u32>().map_err(|_| format!("line {}: IMPORT {pack} needs a major version number", n + 1))?, None => 1 };
                imports.push((pack.to_string(), major));
            }
            Some("EXPORT") => {
                let class = it.next().ok_or(format!("line {}: EXPORT needs a class name (one class per line: `EXPORT Class`)", n + 1))?;
                if it.next().is_some() { return Err(format!("line {}: EXPORT takes one class per line", n + 1)); }
                if !exports.iter().any(|c| c == class) { exports.push(class.to_string()); }
            }
            _ => {}
        }
    }
    Ok(Header { name: name.ok_or("a pack starts with `PACK <name> <version>`")?, major, ns, imports, exports })
}

/// The class of an entity id: the word after the namespace (`os::Process:1@2` is `Process`; `Chat:main` is `Chat`), up to the first colon of the key.
pub fn class_of(eid: &str) -> &str {
    let tail = match eid.split_once("::") { Some((ns, rest)) if !ns.contains(':') => rest, _ => eid };
    tail.split(':').next().unwrap_or("")
}
