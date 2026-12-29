//! The macOS backend: the host, its CPU and memory (`sysctl`), its mounts (`getfsstat`), its network interfaces (`getifaddrs`) and its processes (`libproc`). Every
//! reading is a syscall — the module is a long-lived peer, not a shell and not a Command loop. A source that cannot read its thing carries the failure as a
//! `Source:<name>` node (`observe::failed`), never a panic, so a broken reading is visible on the seat and never silent.
//!
//! This is the polling/reconciliation half of the reactive contract: each turn reads the sources and the bridge publishes only what changed (an unchanged cell keeps
//! its revision). Native OS events (kqueue for processes, `SystemConfiguration` for interfaces) are the next step; the `Source` trait is the seam they plug into.
use crate::observe::{self, Node, Source};
use serde_json::{json, Value as J};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;

// ---- sysctl --------------------------------------------------------------------------------------------------------------------------------

/// A sysctl by name: one call for the length, one for the value.
fn sysctl_bytes(name: &str) -> Result<Vec<u8>, String> {
    let cname = CString::new(name).map_err(|_| format!("bad sysctl name {name}"))?;
    let mut len: libc::size_t = 0;
    if unsafe { libc::sysctlbyname(cname.as_ptr(), ptr::null_mut(), &mut len, ptr::null_mut(), 0) } != 0 || len == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut buf = vec![0u8; len];
    if unsafe { libc::sysctlbyname(cname.as_ptr(), buf.as_mut_ptr() as *mut c_void, &mut len, ptr::null_mut(), 0) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    buf.truncate(len);
    Ok(buf)
}

fn sysctl_str(name: &str) -> Result<String, String> {
    let mut b = sysctl_bytes(name)?;
    if b.last() == Some(&0) { b.pop(); }   // the trailing NUL of a C string
    Ok(String::from_utf8_lossy(&b).into_owned())
}

fn sysctl_u64(name: &str) -> Result<u64, String> {
    let b = sysctl_bytes(name)?;
    match b.len() {
        4 => Ok(u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) as u64),
        8 => Ok(u64::from_ne_bytes(b[..8].try_into().unwrap())),
        n => Err(format!("{n} bytes, not 4 or 8")),
    }
}

/// A `struct timeval` (two `i64`): `kern.boottime`.
fn sysctl_timeval(name: &str) -> Result<(i64, i64), String> {
    let b = sysctl_bytes(name)?;
    if b.len() < 16 { return Err(format!("{} bytes, not a timeval", b.len())); }
    Ok((i64::from_ne_bytes(b[0..8].try_into().unwrap()), i64::from_ne_bytes(b[8..16].try_into().unwrap())))
}

/// The short host name (no domain): what the default namespace is built from.
pub fn hostname() -> String {
    let mut buf = [0i8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr(), buf.len()) } != 0 { return "host".into(); }
    let s = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned();
    s.split('.').next().filter(|s| !s.is_empty()).unwrap_or("host").to_string()
}

fn uts() -> Option<libc::utsname> {
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut u) } != 0 { return None; }
    Some(u)
}
fn cfield(b: &[c_char]) -> String { unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().into_owned() }

// ---- the host ------------------------------------------------------------------------------------------------------------------------------

struct Host;
impl Source for Host {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        let mut n = Node::new(observe::entity_id(ns, "Host", "main")).set("hostname", hostname());
        let (mut ok, mut err) = (true, String::new());
        match uts() {
            Some(u) => { n = n.set("sysname", cfield(&u.sysname)).set("release", cfield(&u.release)).set("version", cfield(&u.version)).set("machine", cfield(&u.machine)); }
            None => { ok = false; err = "uname failed".into(); }
        }
        match sysctl_timeval("kern.boottime") {
            Ok((sec, _)) => n = n.set("boot_time", sec).set("uptime_s", (now - sec as f64).max(0.0)),
            Err(e) => { ok = false; err = format!("kern.boottime: {e}"); }
        }
        if ok { out.push(observe::health(ns, "host", now)); out.push(n.meta("os:sysctl:host", now)); } else { out.push(observe::failed(ns, "host", now, &err)); }
    }
}

// ---- the CPU -------------------------------------------------------------------------------------------------------------------------------

struct Cpu;
impl Source for Cpu {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        let mut n = Node::new(observe::entity_id(ns, "Cpu", "main"));
        let (mut ok, mut err) = (true, String::new());
        for (prop, name) in [("ncpu", "hw.ncpu"), ("logicalcpu", "hw.logicalcpu"), ("physicalcpu", "hw.physicalcpu")] {
            match sysctl_u64(name) { Ok(v) => n = n.set(prop, v), Err(e) => { ok = false; err = format!("{name}: {e}"); } }
        }
        match sysctl_str("machdep.cpu.brand_string") { Ok(s) => n = n.set("brand", s), Err(_) => {} }
        let mut load = [0f64; 3];
        if unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } == 3 {
            n = n.set("load_1", load[0]).set("load_5", load[1]).set("load_15", load[2]);
        }
        if ok { out.push(observe::health(ns, "cpu", now)); out.push(n.meta("os:sysctl:cpu", now)); } else { out.push(observe::failed(ns, "cpu", now, &err)); }
    }
}

// ---- memory --------------------------------------------------------------------------------------------------------------------------------

struct Memory;
impl Source for Memory {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        let mut n = Node::new(observe::entity_id(ns, "Memory", "main"));
        let (mut ok, mut err) = (true, String::new());
        let total = match sysctl_u64("hw.memsize") { Ok(v) => { n = n.set("total_bytes", v); v } Err(e) => { ok = false; err = format!("hw.memsize: {e}"); 0 } };
        let pagesize = sysctl_u64("hw.pagesize").unwrap_or(4096);
        if let Ok(free_pages) = sysctl_u64("vm.page_free_count") {
            let free = free_pages.saturating_mul(pagesize);
            n = n.set("free_bytes", free).set("used_bytes", total.saturating_sub(free));
        }
        if let Ok(b) = sysctl_bytes("vm.swapusage") {   // struct xsw_usage: total, avail, used (u64), pagesize (u64), encrypted (i32)
            if b.len() >= 24 {
                let u = |o: usize| u64::from_ne_bytes(b[o..o + 8].try_into().unwrap());
                n = n.set("swap_total_bytes", u(0)).set("swap_free_bytes", u(8));
            }
        }
        if ok { out.push(observe::health(ns, "memory", now)); out.push(n.meta("os:sysctl:memory", now)); } else { out.push(observe::failed(ns, "memory", now, &err)); }
    }
}

// ---- mounts (filesystems) ------------------------------------------------------------------------------------------------------------------

/// The node key of a mount: its mount point, made id-safe (`/` and `:` become `_`), so `/Volumes/Data` is `Mount:_Volumes_Data`.
fn slug(s: &str) -> String { s.chars().map(|c| if c == '/' || c == ':' || c.is_ascii_whitespace() { '_' } else { c }).collect() }

struct Mounts;
impl Source for Mounts {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        let count = unsafe { libc::getfsstat(ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        if count < 0 { out.push(observe::failed(ns, "mounts", now, &std::io::Error::last_os_error().to_string())); return; }
        let mut buf: Vec<libc::statfs> = vec![unsafe { std::mem::zeroed() }; count as usize];
        let n = unsafe { libc::getfsstat(buf.as_mut_ptr(), (buf.len() * std::mem::size_of::<libc::statfs>()) as c_int, libc::MNT_NOWAIT) };
        if n < 0 { out.push(observe::failed(ns, "mounts", now, &std::io::Error::last_os_error().to_string())); return; }
        out.push(observe::health(ns, "mounts", now));
        for st in buf.iter().take(n as usize) {
            let mp = cfield(&st.f_mntonname);
            if mp.is_empty() { continue; }
            let (bsize, blocks, bavail) = (st.f_bsize as u64, st.f_blocks, st.f_bavail);
            out.push(Node::new(observe::entity_id(ns, "Mount", &slug(&mp)))
                .set("mount_point", mp)
                .set("device", cfield(&st.f_mntfromname))
                .set("fs_type", cfield(&st.f_fstypename))
                .set("read_only", (st.f_flags & (libc::MNT_RDONLY as u32)) != 0)
                .set("total_bytes", bsize.saturating_mul(blocks))
                .set("free_bytes", bsize.saturating_mul(bavail))
                .meta("os:getfsstat", now));
        }
    }
}

// ---- network interfaces --------------------------------------------------------------------------------------------------------------------

fn sockaddr_addr(sa: *const libc::sockaddr) -> Option<(String, &'static str)> {
    if sa.is_null() { return None; }
    unsafe {
        match (*sa).sa_family as c_int {
            libc::AF_INET => { let sin = sa as *const libc::sockaddr_in; Some((std::net::Ipv4Addr::from(u32::from_be((*sin).sin_addr.s_addr)).to_string(), "inet")) }
            libc::AF_INET6 => { let sin6 = sa as *const libc::sockaddr_in6; Some((std::net::Ipv6Addr::from((*sin6).sin6_addr.s6_addr).to_string(), "inet6")) }
            _ => None,
        }
    }
}

struct Net;
impl Source for Net {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        let mut head: *mut libc::ifaddrs = ptr::null_mut();
        if unsafe { libc::getifaddrs(&mut head) } != 0 { out.push(observe::failed(ns, "net", now, &std::io::Error::last_os_error().to_string())); return; }
        out.push(observe::health(ns, "net", now));
        // name -> (flags, addresses)
        let mut seen: std::collections::BTreeMap<String, (u32, Vec<J>)> = std::collections::BTreeMap::new();
        let mut cur = head;
        while !cur.is_null() {
            unsafe {
                let ifa = &*cur;
                let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                let e = seen.entry(name).or_insert((ifa.ifa_flags, Vec::new()));
                e.0 |= ifa.ifa_flags;
                if let Some((addr, _fam)) = sockaddr_addr(ifa.ifa_addr as *const libc::sockaddr) { e.1.push(json!(addr)); }
                cur = ifa.ifa_next;
            }
        }
        unsafe { libc::freeifaddrs(head) };
        for (name, (flags, addrs)) in seen {
            if name.is_empty() { continue; }
            out.push(Node::new(observe::entity_id(ns, "Net", &slug(&name)))
                .set("name", name)
                .set("up", (flags & (libc::IFF_UP as u32)) != 0)
                .set("loopback", (flags & (libc::IFF_LOOPBACK as u32)) != 0)
                .set("addr", J::Array(addrs))
                .meta("os:getifaddrs", now));
        }
    }
}

// ---- processes (libproc) -------------------------------------------------------------------------------------------------------------------

extern "C" {
    fn proc_listallpids(buffer: *mut c_void, buffersize: c_int) -> c_int;
    fn proc_pidinfo(pid: c_int, flavor: c_int, arg: u64, buffer: *mut c_void, buffersize: c_int) -> c_int;
}
const PROC_PIDTBSDINFO: c_int = 3;

/// `struct proc_bsdinfo` (`sys/proc_info.h`), the layout `proc_pidinfo(PROC_PIDTBSDINFO)` fills. A stable id is `pid@start` (the start time is in seconds), so a
/// pid the kernel reuses is a different process (docs/osgraph.md).
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcBsdInfo {
    pbi_flags: u32, pbi_status: u32, pbi_xstatus: u32, pbi_pid: u32, pbi_ppid: u32,
    pbi_uid: u32, pbi_gid: u32, pbi_ruid: u32, pbi_rgid: u32, pbi_svuid: u32, pbi_svgid: u32, rfu_1: u32,
    pbi_comm: [c_char; 16], pbi_name: [c_char; 32],
    pbi_nfiles: u32, pbi_pgid: u32, pbi_pjobc: u32, e_tdev: u32, e_tpgid: u32, pbi_nice: i32,
    pbi_start_tvsec: u64, pbi_start_tvusec: u64,
}

struct Processes { max: usize }
impl Source for Processes {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        let cap = 8192usize;
        let mut pids: Vec<c_int> = vec![0; cap];
        let got = unsafe { proc_listallpids(pids.as_mut_ptr() as *mut c_void, (cap * std::mem::size_of::<c_int>()) as c_int) };
        if got <= 0 { out.push(observe::failed(ns, "processes", now, &std::io::Error::last_os_error().to_string())); return; }
        pids.truncate((got as usize).min(cap));
        pids.retain(|&p| p > 0);
        pids.sort_unstable();
        let capped = pids.len() > self.max;
        pids.truncate(self.max);
        let mut count = 0usize;
        for pid in pids {
            let mut info: ProcBsdInfo = unsafe { std::mem::zeroed() };
            let sz = std::mem::size_of::<ProcBsdInfo>() as c_int;
            let n = unsafe { proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &mut info as *mut ProcBsdInfo as *mut c_void, sz) };
            if n != sz { continue; }
            count += 1;
            let start = info.pbi_start_tvsec;
            let name = { let b = cfield(&info.pbi_name); if b.is_empty() { cfield(&info.pbi_comm) } else { b } };
            let key = format!("{}@{}", info.pbi_pid, start);
            out.push(Node::new(observe::entity_id(ns, "Process", &key))
                .set("pid", info.pbi_pid)
                .set("ppid", info.pbi_ppid)
                .set("uid", info.pbi_uid)
                .set("name", name)
                .set("comm", cfield(&info.pbi_comm))
                .set("start_time", start)
                .meta("os:libproc", now));
        }
        out.push(observe::health(ns, "processes", now));
        out.push(Node::new(observe::entity_id(ns, "Processes", "all"))
            .set("count", count as u64)
            .set("capped", capped)
            .set("max", if self.max == usize::MAX { J::Null } else { J::from(self.max as u64) })   // null: the owner set no cap
            .meta("os:libproc", now));
    }
}

/// The manifest: what a peer publishes so a seat (and its model) can DISCOVER it without being told — its name, a one-line note, and the classes it owns. A seat
/// reads `<ns>::About:main` to learn what a connected peer offers; the graphlink-os node ids are then `<ns>::<Class>:<key>` (docs/osgraph.md).
struct Manifest;
impl Source for Manifest {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        out.push(Node::new(observe::entity_id(ns, "About", "main"))
            .set("name", "graphlink-os")
            .set("note", "this peer maps the host's OS: Host:main, Cpu:main, Memory:main, Mount:<mount point>, Net:<interface>, Process:<pid>@<start>, Processes:all (observed); a Process:<name> is writable to spawn/stop/signal/stdin a program (a command is a list of words, no shell)")
            .set("classes", json!(["Host", "Cpu", "Memory", "Mount", "Net", "Process", "Processes", "Source"]))
            .set("host", hostname())
            .meta("os:manifest", now));
    }
}

/// One source per kind of thing this host exposes; `max_procs` bounds the process collection.
pub fn sources(max_procs: usize) -> Vec<Box<dyn Source>> {
    vec![Box::new(Manifest), Box::new(Host), Box::new(Cpu), Box::new(Memory), Box::new(Mounts), Box::new(Net), Box::new(Processes { max: max_procs })]
}
