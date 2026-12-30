//! The turn of the bridge: the seat's edits make and unmake virtual devices and routes in the sound server, the server's own events refresh the mirror of its devices, and what changed is published.
use crate::peer::Peer;
use crate::sound::{Dev, Kind, Sound};
use graphlink_core::batch;
use serde_json::{json, Map, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A virtual speaker or microphone: the modules it loaded (in the order loaded) and why it is not active, if it is not.
struct Virt { mic: bool, desc: String, modules: Vec<u32>, error: Option<String> }
/// A route: the loopback module while it is active, and why it is not.
struct Route { from: Option<String>, to: Option<String>, module: Option<u32>, error: Option<String> }

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    sound: Box<dyn Sound>,
    devs: Vec<Dev>,
    virtuals: BTreeMap<String, Virt>,
    routes: BTreeMap<String, Route>,
    /// entities the seat is making prop by prop: id -> (props so far, written in this turn); made when a turn passes with no write to it
    drafts: BTreeMap<String, (Map<String, J>, bool)>,
    seen: HashMap<String, Vec<(String, J)>>,
}

/// A name the sound server takes in a module argument without quoting.
fn valid_name(n: &str) -> bool { !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) }
/// What every module this peer loads carries in its arguments, and what the start of a peer unloads (docs/audio-router.md, "Leaving").
pub fn marker(ns: &str) -> String { format!("graphlink.audio={ns}") }
/// A property list as a module argument: the value has its own quotes inside the argument's (a description with spaces survives only so; checked against PulseAudio 17)
fn description_arg(key: &str, desc: &str, ns: &str) -> String { format!("{key}=\"device.description='{desc}' {}\"", marker(ns)) }

impl Bridge {
    pub fn new(peer: Peer, ns: &str, mut sound: Box<dyn Sound>) -> Result<Bridge, String> {
        // an earlier run killed (kill -9) left its modules in the server: they are unloaded, the seat makes its entities again
        let mut left = sound.marked(&marker(ns))?;
        left.sort_unstable_by(|a, b| b.cmp(a));
        for m in left { if let Err(e) = sound.unload(m) { eprintln!("graphlink-audio: cannot unload the leftover module {m}: {e}"); } }
        let devs = sound.devices()?;
        Ok(Bridge { peer, ns: ns.to_string(), sound, devs, virtuals: BTreeMap::new(), routes: BTreeMap::new(), drafts: BTreeMap::new(), seen: HashMap::new() })
    }

    /// One turn: the writes the seat forwarded, the changes the server announced, the publication. `Err` when the server is gone or the link failed.
    pub fn tick(&mut self) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, Bridge::made, Bridge::apply, Bridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        self.make_drafts();
        if self.sound.changed()? { self.refresh()?; }
        if self.peer.is_open() { self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-audio: {e}"); }
        Ok(())
    }

    /// Unloads every module this peer loaded (the end of the peer: it leaves the server as it found it).
    pub fn shutdown(&mut self) {
        for r in self.routes.values_mut() { if let Some(m) = r.module.take() { let _ = self.sound.unload(m); } }
        for v in self.virtuals.values_mut() { for m in std::mem::take(&mut v.modules).into_iter().rev() { let _ = self.sound.unload(m); } }
        for n in self.peer.nodes() { let _ = self.peer.retire(&n); }
        let _ = self.peer.drive();
    }

    /// The server changed: its devices again, the modules that are gone, and the routes that were waiting for a device.
    fn refresh(&mut self) -> Result<(), String> {
        self.devs = self.sound.devices()?;
        let mods: HashSet<u32> = self.sound.modules()?.into_iter().collect();
        for r in self.routes.values_mut() {
            if r.module.is_some_and(|m| !mods.contains(&m)) { r.module = None; r.error = Some("the server dropped the loopback (a device of it is gone)".into()); }
        }
        for v in self.virtuals.values_mut() {
            if v.error.is_none() && v.modules.iter().any(|m| !mods.contains(m)) {
                for m in std::mem::take(&mut v.modules).into_iter().rev() { if mods.contains(&m) { let _ = self.sound.unload(m); } }
                v.error = Some("a module of it is gone from the server".into());
            }
        }
        let waiting: Vec<String> = self.routes.iter().filter(|(_, r)| r.module.is_none() && r.from.is_some() && r.to.is_some()).map(|(k, _)| k.clone()).collect();
        for k in waiting { self.start_route(&k); }
        Ok(())
    }

    fn start_route(&mut self, key: &str) {
        let Some(r) = self.routes.get(key) else { return };
        let (Some(from), Some(to)) = (r.from.clone(), r.to.clone()) else { return };
        let find = |name: &str, kind: Kind| { let real = self.resolve(name); match self.devs.iter().find(|d| d.name == real) {
            None => Err(format!("no {} named {name} (yet)", kind.word())),
            Some(d) if d.kind != kind => Err(format!("{name} is a {}: a route plays from a source to a sink", d.kind.word())),
            Some(_) => Ok(real),
        } };
        let outcome = find(&from, Kind::Source).and_then(|from| find(&to, Kind::Sink).map(|to| (from, to))).and_then(|(from, to)| self.sound.load("module-loopback", &[format!("source={from}"), format!("sink={to}"), format!("sink_input_properties=\"{}\"", marker(&self.ns))]));
        let r = self.routes.get_mut(key).expect("the route is still there");
        match outcome { Ok(m) => { r.module = Some(m); r.error = None; } Err(why) => { r.module = None; r.error = Some(why); } }
    }

    /// The device a route's name means: a device of exactly that name, else the plain name given to a `Virtual` (`n`, `n-feed`, `n.monitor`) as the server really named it.
    fn resolve(&self, name: &str) -> String {
        if self.devs.iter().any(|d| d.name == name) { return name.to_string(); }
        for (n, v) in &self.virtuals {
            let (sink, source) = self.real_names(n, v);
            let monitor_of = |s: &Option<String>| s.as_ref().and_then(|s| self.devs.iter().find(|d| d.monitor_of.as_deref() == Some(s)).map(|d| d.name.clone()));
            let found = if v.mic { match name { x if x == format!("{n}-feed") => sink.clone(), x if x == format!("{n}-feed.monitor") => monitor_of(&sink), x if x == n => source.clone(), _ => None } }
                else { match name { x if x == n => sink.clone(), x if x == format!("{n}.monitor") => monitor_of(&sink), _ => None } };
            if let Some(f) = found { return f; }
        }
        name.to_string()
    }

    /// The names the server really gave a virtual device's sink and source (None while it has announced no such device): the device made by the module this peer loaded, else (a server that does not say) the name asked for.
    fn real_names(&self, n: &str, v: &Virt) -> (Option<String>, Option<String>) {
        let Some(first) = v.modules.first() else { return (None, None) };
        let by_module = |kind: Kind, m: Option<&u32>, asked: &str| {
            let owned = m.and_then(|m| self.devs.iter().find(|d| d.kind == kind && d.owner_module == Some(*m) && (kind == Kind::Sink || d.monitor_of.is_none())));
            owned.or_else(|| self.devs.iter().find(|d| d.name == asked && d.owner_module.is_none())).map(|d| d.name.clone())
        };
        if v.mic { (by_module(Kind::Sink, Some(first), &format!("{n}-feed")), by_module(Kind::Source, v.modules.get(1), n)) }
        else {
            let sink = by_module(Kind::Sink, Some(first), n);
            let monitor = sink.as_ref().and_then(|s| self.devs.iter().find(|d| d.monitor_of.as_deref() == Some(s)).map(|d| d.name.clone()));
            (sink, monitor)
        }
    }

    fn stop_route(&mut self, key: &str) {
        if let Some(r) = self.routes.get_mut(key) { if let Some(m) = r.module.take() { if let Err(e) = self.sound.unload(m) { eprintln!("graphlink-audio: cannot unload module {m}: {e}"); } } }
    }

    /// A virtual device or a route of this id is there (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool {
        match id.strip_prefix(&format!("{}::", self.ns)).and_then(|r| r.split_once(':')) { Some(("Virtual", n)) => self.virtuals.contains_key(n), Some(("Route", n)) => self.routes.contains_key(n), _ => true }
    }

    /// A refused batch takes back what it began: a loopback or a device it loaded is unloaded.
    fn discard(&mut self, id: &str) { self.apply(id, "", &J::Null); }

    /// One edit of the graph. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let rest = id.strip_prefix(&format!("{}::", self.ns));
        let Some((class, name)) = rest.and_then(|r| r.split_once(':')).filter(|(c, _)| *c == "Virtual" || *c == "Route") else {
            return Some(format!("{id}: only {0}::Virtual:<name> and {0}::Route:<key> can be edited (a Device is a mirror of the server)", self.ns));
        };
        if !valid_name(name) { return Some(format!("{id}: a name is letters, digits, _ . - (the server takes no other)")); }
        let name = name.to_string();
        let exists = if class == "Virtual" { self.virtuals.contains_key(&name) } else { self.routes.contains_key(&name) };
        match (prop, value) {
            ("", J::Null) => {
                self.drafts.remove(id);
                if class == "Route" { self.stop_route(&name); self.routes.remove(&name); }
                else if let Some(mut v) = self.virtuals.remove(&name) { for m in std::mem::take(&mut v.modules).into_iter().rev() { if let Err(e) = self.sound.unload(m) { eprintln!("graphlink-audio: cannot unload module {m}: {e}"); } } }
                None
            }
            ("", v) => {
                if exists { return Some(format!("refused: {id} exists (delete it to make another)")); }
                let props = v.get("props").cloned().unwrap_or_else(|| json!({}));
                if class == "Virtual" { self.make_virtual(&name, &props) } else { self.make_route(&name, &props) }
            }
            (p, v) if !exists => { let d = self.drafts.entry(id.to_string()).or_insert_with(|| (Map::new(), false)); d.0.insert(p.to_string(), v.clone()); d.1 = true; None }
            ("from" | "to", v) if class == "Route" => {
                let Some(s) = v.as_str().filter(|s| valid_name(s)) else { return Some(format!("refused: {id}.{prop} is a device name")) };
                let r = self.routes.get_mut(&name).expect("exists");
                if prop == "from" { r.from = Some(s.to_string()) } else { r.to = Some(s.to_string()) }
                self.stop_route(&name);
                self.start_route(&name);
                None
            }
            _ if class == "Route" => Some(format!("{id}.{prop} is not writable: only `from` and `to` are, and deleting the entity stops the route")),
            _ => Some(format!("{id}.{prop} is not writable: a virtual device is made once (delete it and make another)")),
        }
    }

    fn make_virtual(&mut self, name: &str, props: &J) -> Option<String> {
        let kind = props.get("kind").and_then(|k| k.as_str()).unwrap_or("speaker");
        if kind != "speaker" && kind != "microphone" { return Some(format!("refused: kind is `speaker` or `microphone`, not {kind:?}")); }
        let desc = props.get("description").and_then(|d| d.as_str()).unwrap_or(name).to_string();
        if desc.chars().any(|c| c == '"' || c == '\'' || c.is_control()) { return Some("refused: a description has no quotes or control characters".into()); }
        let mic = kind == "microphone";
        let mut v = Virt { mic, desc: desc.clone(), modules: vec![], error: None };
        let sink = if mic { format!("{name}-feed") } else { name.to_string() };
        let sink_desc = if mic { format!("{desc} feed") } else { desc.clone() };
        let steps: Vec<(&str, Vec<String>)> = std::iter::once(("module-null-sink", vec![format!("sink_name={sink}"), description_arg("sink_properties", &sink_desc, &self.ns)]))
            .chain(mic.then(|| ("module-virtual-source", vec![format!("source_name={name}"), format!("master={sink}.monitor"), description_arg("source_properties", &desc, &self.ns)]))).collect();
        for (module, args) in steps {
            match self.sound.load(module, &args) {
                Ok(m) => v.modules.push(m),
                Err(why) => { for m in std::mem::take(&mut v.modules).into_iter().rev() { let _ = self.sound.unload(m); } v.error = Some(why); break; }
            }
        }
        self.virtuals.insert(name.to_string(), v);
        None
    }

    fn make_route(&mut self, key: &str, props: &J) -> Option<String> {
        let end = |k: &str| match props.get(k) { None | Some(J::Null) => Ok(None), Some(J::String(s)) if valid_name(s) => Ok(Some(s.clone())), Some(_) => Err(format!("refused: {k} is a device name (letters, digits, _ . -)")) };
        let (from, to) = match (end("from"), end("to")) { (Ok(f), Ok(t)) => (f, t), (Err(e), _) | (_, Err(e)) => return Some(e) };
        self.routes.insert(key.to_string(), Route { from, to, module: None, error: None });
        self.start_route(key);
        None
    }

    /// The entities written prop by prop in an earlier turn and not since are made now, once, with what was written; one the peer cannot make exists with the reason in `error`.
    fn make_drafts(&mut self) {
        let ready: Vec<String> = self.drafts.iter().filter(|(_, d)| !d.1).map(|(k, _)| k.clone()).collect();
        for d in self.drafts.values_mut() { d.1 = false; }
        for id in ready {
            let Some((props, _)) = self.drafts.remove(&id) else { continue };
            let v = json!({"props": props});
            if let Some(why) = self.apply(&id, "", &v) {
                let why = why.strip_prefix("refused: ").unwrap_or(&why).to_string();
                let name = id.rsplit_once(':').map(|x| x.1).unwrap_or("").to_string();
                if id.contains("::Virtual:") { self.virtuals.insert(name, Virt { mic: false, desc: String::new(), modules: vec![], error: Some(why) }); }
                else { self.routes.insert(name, Route { from: None, to: None, module: None, error: Some(why) }); }
            }
        }
    }

    fn put(&mut self, live: &mut HashSet<String>, seen: &mut HashMap<String, Vec<(String, J)>>, eid: String, class: &str, props: Vec<(String, J)>, setters: &[&str]) {
        let meta_id = format!("{}::#meta:{}", self.ns, eid.strip_prefix(&format!("{}::", self.ns)).unwrap_or(&eid));
        live.insert(eid.clone());
        live.insert(meta_id.clone());
        if self.seen.get(&eid) != Some(&props) {
            for (k, v) in &props { if let Err(e) = self.peer.publish(&eid, k, v) { eprintln!("graphlink-audio: cannot publish {eid}.{k} yet: {e}"); } }
            let meta = json!({"class": class, "parents": [class], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": setters.iter().map(|s| json!({"name": s, "prop": s})).collect::<Vec<_>>()});
            if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-audio: cannot publish {meta_id} yet: {e}"); }
        }
        seen.insert(eid, props);
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        let ns = self.ns.clone();
        let s = |x: &str| J::String(x.to_string());
        let opt = |x: &Option<String>| x.as_ref().map(|v| json!(v)).unwrap_or(J::Null);
        for d in self.devs.clone() {
            let props = vec![("kind".into(), s(d.kind.word())), ("description".into(), s(&d.description)), ("state".into(), s(&d.state)), ("volume".into(), d.volume.map(|v| json!(v)).unwrap_or(J::Null)), ("muted".into(), json!(d.muted)), ("monitor_of".into(), opt(&d.monitor_of))];
            self.put(&mut live, &mut seen, format!("{ns}::Device:{}", d.name), "Device", props, &[]);
        }
        let virtuals: Vec<(String, J, J, J, J, J)> = self.virtuals.iter().map(|(n, v)| {
            let (sink, source) = self.real_names(n, v);
            let (sink, source) = (opt(&sink), opt(&source));
            let desc = if v.desc.is_empty() { n.clone() } else { v.desc.clone() };
            (n.clone(), json!(if v.mic { "microphone" } else { "speaker" }), json!(desc), sink.clone(), source.clone(), json!(!v.modules.is_empty() && v.error.is_none() && !sink.is_null() && !source.is_null()))
        }).collect();
        for (n, kind, desc, sink, source, active) in virtuals {
            let error = opt(&self.virtuals[&n].error);
            let props = vec![("kind".into(), kind), ("description".into(), desc), ("sink".into(), sink), ("source".into(), source), ("active".into(), active), ("error".into(), error)];
            self.put(&mut live, &mut seen, format!("{ns}::Virtual:{n}"), "Virtual", props, &[]);
        }
        let routes: Vec<(String, Vec<(String, J)>)> = self.routes.iter().map(|(k, r)| (k.clone(), vec![("from".into(), opt(&r.from)), ("to".into(), opt(&r.to)), ("active".into(), json!(r.module.is_some())), ("error".into(), opt(&r.error))])).collect();
        for (k, props) in routes { self.put(&mut live, &mut seen, format!("{ns}::Route:{k}"), "Route", props, &["from", "to"]); }
        let about = vec![("doc".into(), s(ABOUT_DOC)), ("text".into(), s(&about_text(&ns)))];
        self.put(&mut live, &mut seen, format!("{ns}::About:main"), "About", about, &[]);
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-audio: cannot retire {gone}: {e}"); } }
    }
}

const ABOUT_DOC: &str = "an audio router: the sound server's devices, virtual speakers and microphones, and routes between them";
/// What the peer says about itself on `<ns>::About:main`: how a mind uses it.
fn about_text(ns: &str) -> String {
    "This peer routes audio through the machine's sound server. <ns>::Device:<name> is every source (microphone, or the monitor of a sink) and sink (speaker) the server has: kind, description, state, volume, muted, monitor_of; read only. \
Create <ns>::Virtual:<name> with kind `speaker` (a sink other programs play to; read its monitor from `source`) or `microphone` (a source other programs record from, fed by what is routed to its `sink`) and a description (the name a program's menu shows); read sink, source, active, error; delete it to remove it. \
Create <ns>::Route:<key> with from (a source Device name) and to (a sink Device name): audio flows from the source into the sink while active is true; error says why not (a device is missing; it is tried again when devices change); write from or to to change it, delete it to stop it. \
To give Chrome or Meet a microphone and a speaker: make a microphone and a speaker, then route the other peers' devices to the microphone's sink and the speaker's source to where you listen. To point graphlink-voice or graphlink-speech at a device, start them with the ALSA device `pulse` and the environment PULSE_SOURCE=<source name> (voice) or PULSE_SINK=<sink name> (speech)."
        .replace("<ns>", ns)
}
