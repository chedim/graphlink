//! The sound server behind a trait. The real one is `pactl` (docs/audio-router.md, "How it talks to the server"): the sound server's own tool, so nothing is linked and the program cross-builds anywhere.
use serde_json::Value as J;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind { Source, Sink }
impl Kind { pub fn word(self) -> &'static str { match self { Kind::Source => "source", Kind::Sink => "sink" } } }

/// One source or sink of the server.
#[derive(Clone, Debug, PartialEq)]
pub struct Dev { pub name: String, pub kind: Kind, pub description: String, pub state: String, pub volume: Option<f64>, pub muted: bool, pub monitor_of: Option<String>, pub owner_module: Option<u32> }

pub trait Sound {
    /// Every source and sink the server has now.
    fn devices(&mut self) -> Result<Vec<Dev>, String>;
    /// The indexes of the modules loaded in the server now.
    fn modules(&mut self) -> Result<Vec<u32>, String>;
    /// The indexes of the loaded modules whose arguments contain `marker`.
    fn marked(&mut self, marker: &str) -> Result<Vec<u32>, String>;
    /// Loads a module (`key=value` arguments); its index, or the server's words.
    fn load(&mut self, module: &str, args: &[String]) -> Result<u32, String>;
    fn unload(&mut self, idx: u32) -> Result<(), String>;
    /// Whether the server said something changed since the last call; `Err` when the server is gone.
    fn changed(&mut self) -> Result<bool, String>;
}

enum Note { Event, Ended }

pub struct Pactl { program: String, child: Child, rx: Receiver<Note> }

impl Pactl {
    /// Starts the subscription (before the first listing, so no change falls between the two).
    pub fn start(program: &str) -> Result<Pactl, String> {
        let mut child = Command::new(program).arg("subscribe").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("cannot run {program}: {e}"))?;
        let out = child.stdout.take().ok_or("pactl subscribe has no output")?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                // "Event 'change' on sink #3": the devices and the modules are what is mirrored; the streams are not
                if ["on sink #", "on source #", "on module #"].iter().any(|k| line.contains(k)) && tx.send(Note::Event).is_err() { return; }
            }
            let _ = tx.send(Note::Ended);
        });
        Ok(Pactl { program: program.to_string(), child, rx })
    }

    fn run(&self, args: &[&str]) -> Result<String, String> {
        let o = Command::new(&self.program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("cannot run {}: {e}", self.program))?;
        if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()) }
        else { let e = String::from_utf8_lossy(&o.stderr); Err(if e.trim().is_empty() { format!("{} {} failed ({})", self.program, args.join(" "), o.status) } else { e.trim().to_string() }) }
    }
}

impl Drop for Pactl { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

impl Sound for Pactl {
    fn devices(&mut self) -> Result<Vec<Dev>, String> {
        let sinks = self.run(&["-f", "json", "list", "sinks"])?;
        let sources = self.run(&["-f", "json", "list", "sources"])?;
        parse_devices(&sinks, &sources)
    }
    fn modules(&mut self) -> Result<Vec<u32>, String> { Ok(parse_modules(&self.run(&["list", "short", "modules"])?)) }
    fn marked(&mut self, marker: &str) -> Result<Vec<u32>, String> { Ok(parse_marked(&self.run(&["list", "short", "modules"])?, marker)) }
    fn load(&mut self, module: &str, args: &[String]) -> Result<u32, String> {
        let mut a: Vec<&str> = vec!["load-module", module];
        a.extend(args.iter().map(String::as_str));
        let out = self.run(&a)?;
        out.lines().last().and_then(|l| l.trim().parse().ok()).ok_or_else(|| format!("{module} loaded but the server gave no index: {out:?}"))
    }
    fn unload(&mut self, idx: u32) -> Result<(), String> { self.run(&["unload-module", &idx.to_string()]).map(|_| ()) }
    fn changed(&mut self) -> Result<bool, String> {
        let mut any = false;
        loop {
            match self.rx.try_recv() {
                Ok(Note::Event) => any = true,
                Ok(Note::Ended) | Err(TryRecvError::Disconnected) => return Err("the sound server went away (pactl subscribe ended)".into()),
                Err(TryRecvError::Empty) => return Ok(any),
            }
        }
    }
}

/// The devices from `pactl -f json list sinks` and `... sources`.
pub fn parse_devices(sinks: &str, sources: &str) -> Result<Vec<Dev>, String> {
    let list = |t: &str, what: &str| -> Result<Vec<J>, String> {
        match serde_json::from_str::<J>(t) { Ok(J::Array(a)) => Ok(a), Ok(_) => Err(format!("pactl list {what}: not a list")), Err(e) => Err(format!("pactl list {what}: not JSON (pactl 16 or newer is needed): {e}")) }
    };
    let sinks = list(sinks, "sinks")?;
    let monitors: HashMap<String, String> = sinks.iter().filter_map(|s| Some((s.get("monitor_source").or_else(|| s.get("monitor_source_name"))?.as_str()?.to_string(), s.get("name")?.as_str()?.to_string()))).collect();
    let one = |v: &J, kind: Kind| -> Option<Dev> {
        let name = v.get("name")?.as_str()?.to_string();
        let volume = v.get("volume").and_then(|v| v.as_object()).and_then(|o| o.values().next()).and_then(|c| c.get("value_percent")).and_then(|p| p.as_str()).and_then(|p| p.trim_end_matches('%').trim().parse::<f64>().ok());
        Some(Dev {
            owner_module: v.get("owner_module").and_then(|m| m.as_u64()).map(|m| m as u32),
            monitor_of: if kind == Kind::Source { monitors.get(&name).cloned() } else { None },
            description: v.get("description").and_then(|d| d.as_str()).unwrap_or("").to_string(),
            state: v.get("state").and_then(|d| d.as_str()).unwrap_or("").to_lowercase(),
            muted: v.get("mute").and_then(|m| m.as_bool()).unwrap_or(false),
            name, kind, volume,
        })
    };
    let mut out: Vec<Dev> = sinks.iter().filter_map(|s| one(s, Kind::Sink)).collect();
    out.extend(list(sources, "sources")?.iter().filter_map(|s| one(s, Kind::Source)));
    Ok(out)
}

/// The module indexes from `pactl list short modules` (one per line, tab separated, the index first).
pub fn parse_modules(text: &str) -> Vec<u32> { text.lines().filter_map(|l| l.split_whitespace().next()?.parse().ok()).collect() }

/// The module indexes from `pactl list short modules` whose line (index, name, arguments) contains `marker`.
pub fn parse_marked(text: &str, marker: &str) -> Vec<u32> { text.lines().filter(|l| l.contains(marker)).filter_map(|l| l.split_whitespace().next()?.parse().ok()).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn devices_are_read_from_pactl_json_with_the_monitor_tied_to_its_sink() {
        let sinks = r#"[{"index":1,"name":"alsa_out.x","description":"Built-in","state":"RUNNING","mute":false,"monitor_source_name":"alsa_out.x.monitor","volume":{"front-left":{"value":49152,"value_percent":"75%"},"front-right":{"value":49152,"value_percent":"75%"}}}]"#;
        let sources = r#"[{"index":2,"name":"alsa_out.x.monitor","description":"Monitor of Built-in","state":"SUSPENDED","mute":true,"volume":{}},{"index":3,"name":"alsa_in.y","description":"Mic","state":"IDLE","mute":false,"volume":{"mono":{"value_percent":"100%"}}}]"#;
        let d = parse_devices(sinks, sources).unwrap();
        assert_eq!(d.len(), 3);
        assert_eq!((d[0].name.as_str(), d[0].kind, d[0].volume, d[0].state.as_str()), ("alsa_out.x", Kind::Sink, Some(75.0), "running"));
        assert_eq!((d[1].monitor_of.as_deref(), d[1].muted, d[1].volume), (Some("alsa_out.x"), true, None));
        assert_eq!((d[2].monitor_of.clone(), d[2].volume), (None, Some(100.0)));
    }
    #[test]
    fn the_device_names_the_module_that_made_it_and_the_marked_modules_are_found_by_their_arguments() {
        let sinks = r#"[{"index":1,"name":"s","owner_module":12,"description":"","state":"IDLE","mute":false,"monitor_source_name":"s.monitor","volume":{}}]"#;
        let sources = r#"[{"index":2,"name":"output.v","owner_module":13,"description":"","state":"IDLE","mute":false,"volume":{}},{"index":3,"name":"x","owner_module":null,"description":"","state":"IDLE","mute":false,"volume":{}}]"#;
        let d = parse_devices(sinks, sources).unwrap();
        assert_eq!((d[0].owner_module, d[1].owner_module, d[2].owner_module), (Some(12), Some(13), None));
        let pa17 = r#"[{"index":1,"name":"s","owner_module":12,"description":"","state":"IDLE","mute":false,"monitor_source":"s.monitor","volume":{}}]"#;
        let d = parse_devices(pa17, r#"[{"index":2,"name":"s.monitor","description":"","state":"IDLE","mute":false,"volume":{}}]"#).unwrap();
        assert_eq!(d[1].monitor_of.as_deref(), Some("s"), "PulseAudio 17 names the key monitor_source");
        assert_eq!(parse_marked("0\tmodule-x\t\n12\tmodule-null-sink\tsink_name=s sink_properties=graphlink.audio=audio\n14\tmodule-null-sink\tsink_name=t\n", "graphlink.audio=audio"), vec![12]);
    }
    #[test]
    fn a_pactl_that_prints_no_json_is_named_as_too_old() {
        assert!(parse_devices("Sink #1", "[]").unwrap_err().contains("16 or newer"));
    }
    #[test]
    fn module_indexes_are_the_first_column() {
        assert_eq!(parse_modules("0\tmodule-native-protocol-unix\t\n12\tmodule-null-sink\tsink_name=x\n"), vec![0, 12]);
    }
}
