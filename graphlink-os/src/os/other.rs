//! Every OS backend but macOS: the module is written for the host it runs on, and macOS is the one that is built first. This backend maps the host's name and the processes (read from `/proc`: `os/procfs.rs`)
//! and nothing else, and says so, so a seat that meets it knows the reading is thin rather than wrong.
use crate::observe::{self, Node, Source};

pub fn hostname() -> String {
    std::env::var("HOSTNAME").ok().or_else(|| std::env::var("COMPUTERNAME").ok()).filter(|s| !s.is_empty()).map(|s| s.split('.').next().unwrap_or("host").to_string()).unwrap_or_else(|| "host".to_string())
}

struct Host;
impl Source for Host {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        out.push(observe::health(ns, "host", now));
        out.push(Node::new(observe::entity_id(ns, "Host", "main")).set("hostname", hostname()).set("sysname", std::env::consts::OS).meta("os:unsupported", now));
        out.push(observe::failed(ns, "os", now, "this OS has no backend yet; only the host name and the processes are mapped"));
    }
}

struct Processes { max: usize }
impl Source for Processes {
    fn observe(&mut self, ns: &str, now: f64, out: &mut Vec<Node>) {
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
        match super::procfs::observe(std::path::Path::new("/proc"), ns, now, self.max, ticks, out) {
            Ok(()) => out.push(observe::health(ns, "processes", now)),
            Err(why) => out.push(observe::failed(ns, "processes", now, &why)),
        }
    }
}

pub fn sources(max_procs: usize) -> Vec<Box<dyn Source>> { vec![Box::new(Host), Box::new(Processes { max: max_procs })] }
