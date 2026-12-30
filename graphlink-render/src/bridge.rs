//! The turn of the bridge: the seat's edits of the graph (Surface, Camera, Node, Pick) are validated and stored, a changed scene is drawn through `draw` (the renderer library), and what changed is published
//! (the frame as base64 PNG, the status, the pick's hit).
use crate::b64;
use crate::draw::{self, Camera, Item, Kind, Scene};
use crate::peer::Peer;
use crate::window::{Pointer, Presenter};
use graphlink_core::batch;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};

/// the props the seat may write, by class (anything else is the peer's and read-only)
fn writable(cls: &str) -> &'static [&'static str] {
    match cls {
        "Surface" => &["width", "height", "background", "camera", "root", "output", "title"],
        "Camera" => &["mode", "near", "far", "yaw", "pitch", "dist", "fov", "tx", "ty", "tz", "zoom"],
        "Node" => &["parent", "kind", "pos", "size", "colour"],
        "Pick" => &["at"],
        _ => &[],
    }
}

struct Ent { cls: String, props: BTreeMap<String, J> }

/// the last drawing of a surface: its size, the nodes by index of the id buffer, the id buffer
struct Drawing { w: usize, h: usize, ids: Vec<String>, idbuf: Option<Vec<u32>> }
/// an open window: the size it was opened at, the last pointer reported, the count of changes
struct Win { w: usize, h: usize, last: Option<Pointer>, seq: u64 }
struct FrameOut { png: String, w: usize, h: usize, seq: u64 }

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    ents: BTreeMap<String, Ent>,
    status: BTreeMap<String, String>,
    drawings: BTreeMap<String, Drawing>,
    frames: BTreeMap<String, FrameOut>,
    scene_dirty: bool,
    pick_dirty: bool,
    seen: HashMap<String, Vec<(String, J)>>,
    presenter: Option<Box<dyn Presenter>>,
    windows: BTreeMap<String, Win>,
    /// the pixels of the last drawing of each surface that has a window output
    pixels: BTreeMap<String, Vec<u8>>,
    /// the surfaces whose window the person closed (or could not open): not opened again until `output` is written
    closed: HashSet<String>,
}

fn colour(v: &J) -> Option<[u8; 3]> {
    let s = v.as_str()?.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|c| c.is_ascii_hexdigit()))?;
    let n = u32::from_str_radix(s, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}
fn nums(v: &J, n: usize) -> Option<Vec<f64>> { let a = v.as_array().filter(|a| a.len() == n)?; a.iter().map(|x| x.as_f64()).collect() }

impl Bridge {
    pub fn new(peer: Peer, ns: &str) -> Bridge {
        Bridge { peer, ns: ns.to_string(), ents: BTreeMap::new(), status: BTreeMap::new(), drawings: BTreeMap::new(), frames: BTreeMap::new(), scene_dirty: false, pick_dirty: false, seen: HashMap::new(), presenter: None, windows: BTreeMap::new(), pixels: BTreeMap::new(), closed: HashSet::new() }
    }

    /// the window seam: without one `output: \"window\"` is a status
    pub fn with_presenter(mut self, p: Box<dyn Presenter>) -> Bridge { self.presenter = Some(p); self }

    /// One turn: the writes the seat forwarded, then the drawing of what changed, then the publication.
    pub fn tick(&mut self) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, Bridge::made, Bridge::apply, Bridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        if self.peer.is_open() { self.render_all(); self.windows_turn(); self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-render: {e}"); }
        Ok(())
    }

    /// `(class, name)` of `<ns>::<Class>:<name>`
    fn split<'a>(&self, id: &'a str) -> Result<(&'a str, &'a str), String> {
        let rest = id.strip_prefix(&format!("{}::", self.ns)).ok_or_else(|| format!("{id}: not in the namespace {}", self.ns))?;
        let (cls, name) = rest.split_once(':').filter(|(_, n)| !n.is_empty()).ok_or_else(|| format!("{id}: not <class>:<name>"))?;
        if writable(cls).is_empty() { return Err(format!("{id}: only Surface, Camera, Node and Pick can be edited (the Frame, the Pointer and the status are the peer's)")); }
        Ok((cls, name))
    }

    fn check(&self, cls: &str, prop: &str, v: &J) -> Result<(), String> {
        if !writable(cls).contains(&prop) { return Err(format!("{cls}.{prop} is not writable")); }
        if v.is_null() { return Ok(()); }   // null takes the prop away
        let bad = |what: &str| Err(format!("refused: {cls}.{prop} is {what}"));
        let rel = |class: &str| v.as_str().is_some_and(|s| s.strip_prefix(&format!("{}::{class}:", self.ns)).is_some_and(|n| !n.is_empty()));
        match (cls, prop) {
            ("Surface", "width" | "height") => if v.as_f64().is_some_and(|n| n >= 1.0) { Ok(()) } else { bad("a number of pixels, 1 or more") },
            ("Surface", "background") | ("Node", "colour") => if colour(v).is_some() { Ok(()) } else { bad("#rrggbb") },
            ("Surface", "camera") => if rel("Camera") { Ok(()) } else { bad(&format!("the id of a {}::Camera", self.ns)) },
            ("Surface", "root") | ("Node", "parent") => if rel("Node") { Ok(()) } else { bad(&format!("the id of a {}::Node", self.ns)) },
            ("Surface", "output") => if v == "png" || v == "window" { Ok(()) } else { bad("\"png\", \"window\" or null") },
            ("Surface", "title") => if v.is_string() { Ok(()) } else { bad("text") },
            ("Camera", "mode") => if v == "persp" || v == "flat" { Ok(()) } else { bad("\"persp\" or \"flat\"") },
            ("Camera", _) => if v.as_f64().is_some() { Ok(()) } else { bad("a number") },
            ("Node", "kind") => if v == "box" || v == "quad" { Ok(()) } else { bad("\"box\" or \"quad\"") },
            ("Node", "pos" | "size") => if nums(v, 3).is_some() { Ok(()) } else { bad("[x, y, z], numbers") },
            ("Pick", "at") => if nums(v, 2).is_some() { Ok(()) } else { bad("[x, y], numbers") },
            _ => unreachable!(),
        }
    }

    /// An entity of this id is there (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool { self.ents.contains_key(id) }

    /// A refused batch takes back the entities it began.
    fn discard(&mut self, id: &str) { if self.ents.remove(id).is_some() { self.scene_dirty = true; self.pick_dirty = true; } }

    /// One edit of the graph. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let (cls, _) = match self.split(id) { Ok(c) => c, Err(why) => return Some(why) };
        let cls = cls.to_string();
        match (prop, value) {
            ("", J::Null) => { self.ents.remove(id); self.touch(&cls); None }
            ("", v) => {
                let props = v.get("props").and_then(|p| p.as_object()).cloned().unwrap_or_default();
                for (k, x) in &props { if let Err(why) = self.check(&cls, k, x) { return Some(format!("{id}: {why}")); } }
                let e = self.ents.entry(id.to_string()).or_insert_with(|| Ent { cls: cls.clone(), props: BTreeMap::new() });
                for (k, x) in props { if x.is_null() { e.props.remove(&k); } else { e.props.insert(k, x); } }
                self.forget_closed(id, "");
                self.touch(&cls);
                None
            }
            (p, v) => {
                if let Err(why) = self.check(&cls, p, v) { return Some(format!("{id}: {why}")); }
                let e = self.ents.entry(id.to_string()).or_insert_with(|| Ent { cls: cls.clone(), props: BTreeMap::new() });
                if v.is_null() { e.props.remove(p); } else { e.props.insert(p.to_string(), v.clone()); }
                self.forget_closed(id, p);
                self.touch(&cls);
                None
            }
        }
    }
    fn forget_closed(&mut self, id: &str, prop: &str) { if prop == "output" || prop.is_empty() { if let Some(n) = id.rsplit(':').next() { self.closed.remove(n); } } }
    fn touch(&mut self, cls: &str) { if cls == "Pick" { self.pick_dirty = true } else { self.scene_dirty = true } }

    fn prop<'a>(&'a self, id: &str, p: &str) -> Option<&'a J> { self.ents.get(id).and_then(|e| e.props.get(p)) }

    /// the scene of a surface, or what is missing
    fn build(&self, sid: &str) -> Result<Scene, String> {
        let need = |id: &str, p: &str| self.prop(id, p).ok_or_else(|| format!("needs {p}"));
        let w = need(sid, "width")?.as_f64().unwrap_or(1.0).floor() as usize;
        let h = need(sid, "height")?.as_f64().unwrap_or(1.0).floor() as usize;
        let background = colour(need(sid, "background")?).unwrap_or([0; 3]);
        let cid = need(sid, "camera")?.as_str().unwrap_or("").to_string();
        let root = need(sid, "root")?.as_str().unwrap_or("").to_string();
        if !self.ents.contains_key(&cid) { return Err(format!("{cid} does not exist")); }
        if !self.ents.contains_key(&root) { return Err(format!("{root} does not exist")); }
        let cn = |p: &str| -> Result<f64, String> { self.prop(&cid, p).and_then(|v| v.as_f64()).ok_or_else(|| format!("camera needs {p}")) };
        let camera = match self.prop(&cid, "mode").and_then(|m| m.as_str()) {
            Some("persp") => Camera::Persp { near: cn("near")?, far: cn("far")?, yaw: cn("yaw")?, pitch: cn("pitch")?, dist: cn("dist")?, fov: cn("fov")?, t: [cn("tx")?, cn("ty")?, cn("tz")?] },
            Some("flat") => Camera::Flat { near: cn("near")?, far: cn("far")?, tx: cn("tx")?, ty: cn("ty")?, zoom: cn("zoom")? },
            _ => return Err("camera needs mode".into()),
        };
        // the hierarchy: children by parent; the world position of a node is the sum of the `pos` along its chain (a missing pos is the origin)
        let mut kids: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (id, e) in &self.ents { if e.cls == "Node" { if let Some(p) = e.props.get("parent").and_then(|p| p.as_str()) { kids.entry(p).or_default().push(id); } } }
        let mut items = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut stack = vec![(root, [0.0; 3])];
        while let Some((id, base)) = stack.pop() {
            if !seen.insert(id.clone()) { continue; }   // a cycle is walked once
            let pos = self.prop(&id, "pos").and_then(|p| nums(p, 3)).unwrap_or(vec![0.0; 3]);
            let at = [base[0] + pos[0], base[1] + pos[1], base[2] + pos[2]];
            let kind = match self.prop(&id, "kind").and_then(|k| k.as_str()) { Some("box") => Some(Kind::Box), Some("quad") => Some(Kind::Quad), _ => None };
            if let (Some(kind), Some(size), Some(rgb)) = (kind, self.prop(&id, "size").and_then(|s| nums(s, 3)), self.prop(&id, "colour").and_then(colour)) {
                items.push(Item { id: id.clone(), kind, at, size: [size[0], size[1], size[2]], rgb });
            }
            for k in kids.get(id.as_str()).into_iter().flatten().rev() { stack.push((k.to_string(), at)); }
        }
        Ok(Scene { w, h, background, camera, items })
    }

    fn render_all(&mut self) {
        if !self.scene_dirty && !self.pick_dirty { return; }
        let surfaces: Vec<String> = self.ents.iter().filter(|(_, e)| e.cls == "Surface").map(|(id, _)| id.clone()).collect();
        for sid in surfaces {
            let name = sid.rsplit(':').next().unwrap_or("").to_string();
            let wants_ids = self.ents.contains_key(&format!("{}::Pick:{name}", self.ns));
            let out = self.prop(&sid, "output").and_then(|o| o.as_str()).unwrap_or("").to_string();
            let (png, window) = (out == "png", out == "window");
            let missing_ids = wants_ids && self.drawings.get(&name).is_none_or(|d| d.idbuf.is_none());
            if !self.scene_dirty && !missing_ids { continue; }
            let scene = match self.build(&sid) { Ok(s) => s, Err(why) => { self.status.insert(name.clone(), why); self.drawings.remove(&name); continue; } };
            self.status.insert(name.clone(), "ok".into());
            if !(self.scene_dirty && (png || window)) && !wants_ids { self.drawings.remove(&name); continue; }
            let out = draw::draw(&scene, wants_ids);
            if window && self.scene_dirty { self.pixels.insert(name.clone(), out.rgba.clone()); }
            self.drawings.insert(name.clone(), Drawing { w: scene.w, h: scene.h, ids: scene.items.iter().map(|i| i.id.clone()).collect(), idbuf: out.ids });
            if self.scene_dirty && png {
                match draw::png(scene.w, scene.h, &out.rgba) {
                    Ok(bytes) => { let seq = self.frames.get(&name).map_or(0, |f| f.seq) + 1; self.frames.insert(name, FrameOut { png: b64::encode(&bytes), w: scene.w, h: scene.h, seq }); }
                    Err(why) => { self.status.insert(name, why); }
                }
            }
        }
        // a surface that is gone takes its frame and drawing with it
        let live: HashSet<String> = self.ents.iter().filter(|(_, e)| e.cls == "Surface").map(|(id, _)| id.rsplit(':').next().unwrap_or("").to_string()).collect();
        self.status.retain(|n, _| live.contains(n));
        self.drawings.retain(|n, _| live.contains(n));
        self.frames.retain(|n, _| live.contains(n));
        self.pixels.retain(|n, _| live.contains(n));
        self.scene_dirty = false;
        self.pick_dirty = false;
    }

    /// the windows: open what is asked, show, report the pointer, close what is gone; the toolkit is not called for a surface without a window output
    fn windows_turn(&mut self) {
        let wanted: Vec<String> = self.ents.iter().filter(|(_, e)| e.cls == "Surface" && e.props.get("output").is_some_and(|o| o == "window")).map(|(id, _)| id.rsplit(':').next().unwrap_or("").to_string()).collect();
        let gone: Vec<String> = self.windows.keys().filter(|n| !wanted.contains(n)).cloned().collect();
        for n in gone { self.windows.remove(&n); if let Some(p) = self.presenter.as_mut() { p.close(&n); } }
        self.closed.retain(|n| wanted.contains(n));
        for name in wanted {
            let sid = format!("{}::Surface:{name}", self.ns);
            if self.closed.contains(&name) { continue; }
            let Some(p) = self.presenter.as_mut() else { self.status.insert(name.clone(), "no window is available in this build".into()); self.closed.insert(name); continue };
            let Some(px) = self.pixels.get(&name) else { continue };   // not drawn yet (or the scene is incomplete: the status says)
            let dims = self.drawings.get(&name).map(|d| (d.w, d.h));
            let Some((w, h)) = dims else { continue };
            if self.windows.get(&name).is_some_and(|win| (win.w, win.h) != (w, h)) { self.windows.remove(&name); p.close(&name); }
            if !self.windows.contains_key(&name) {
                let title = self.ents.get(&sid).and_then(|e| e.props.get("title")).and_then(|t| t.as_str()).unwrap_or(&name).to_string();
                if let Err(why) = p.open(&name, &title, w, h) { self.status.insert(name.clone(), why); self.closed.insert(name); continue; }
                self.windows.insert(name.clone(), Win { w, h, last: None, seq: 0 });
            }
            p.present(&name, w, h, px);
            if !p.is_open(&name) { p.close(&name); self.windows.remove(&name); self.closed.insert(name); continue; }
            let now = p.pointer(&name);
            let win = self.windows.get_mut(&name).expect("opened above");
            if win.last != Some(now) {
                win.last = Some(now);
                win.seq += 1;
                if let (Some(x), Some(y)) = (now.x, now.y) {
                    let pick = format!("{}::Pick:{name}", self.ns);
                    if let Some(e) = self.ents.get_mut(&pick) { e.props.insert("at".into(), json!([x, y])); self.pick_dirty = true; }
                }
            }
        }
    }

    fn hit(&self, name: &str) -> (J, J) {
        let at = self.prop(&format!("{}::Pick:{name}", self.ns), "at").and_then(|a| nums(a, 2));
        let (Some(at), Some(d)) = (at, self.drawings.get(name)) else { return (J::Null, J::Null) };
        let echo = self.prop(&format!("{}::Pick:{name}", self.ns), "at").cloned().unwrap_or(J::Null);
        let (x, y) = (at[0].floor(), at[1].floor());
        if x < 0.0 || y < 0.0 || x >= d.w as f64 || y >= d.h as f64 { return (echo, J::Null); }
        match d.idbuf.as_ref().map(|b| b[y as usize * d.w + x as usize]) {
            Some(n) if n > 0 => (echo, json!(d.ids[n as usize - 1])),
            _ => (echo, J::Null),
        }
    }

    fn sync(&mut self) {
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        let mut all: Vec<(String, String, Vec<(String, J)>, Vec<&str>)> = Vec::new();
        for (id, e) in &self.ents {
            let name = id.rsplit(':').next().unwrap_or("").to_string();
            let mut props: Vec<(String, J)> = e.props.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            match e.cls.as_str() {
                "Surface" => {
                    props.push(("closed".into(), json!(self.closed.contains(&name))));
                    props.push(("status".into(), json!(self.status.get(&name).cloned().unwrap_or_else(|| "needs width".into()))));
                    if self.frames.contains_key(&name) { props.push(("frame".into(), json!(format!("{}::Frame:{name}", self.ns)))); }
                }
                "Pick" => { let (f, h) = self.hit(&name); props.retain(|(k, _)| k != "at"); props.push(("at".into(), e.props.get("at").cloned().unwrap_or(J::Null))); props.push(("for".into(), f)); props.push(("hit".into(), h)); }
                _ => {}
            }
            all.push((id.clone(), e.cls.clone(), props, writable(&e.cls).to_vec()));
        }
        for (name, win) in &self.windows {
            let p = win.last.unwrap_or_default();
            let props = vec![("x".to_string(), p.x.map_or(J::Null, |v| json!(v))), ("y".into(), p.y.map_or(J::Null, |v| json!(v))), ("down".into(), json!(p.down)), ("wheel".into(), json!(p.wheel)), ("seq".into(), json!(win.seq))];
            all.push((format!("{}::Pointer:{name}", self.ns), "Pointer".into(), props, vec![]));
        }
        for (name, f) in &self.frames {
            let props = vec![("png".to_string(), json!(f.png)), ("width".into(), json!(f.w)), ("height".into(), json!(f.h)), ("seq".into(), json!(f.seq))];
            all.push((format!("{}::Frame:{name}", self.ns), "Frame".into(), props, vec![]));
        }
        for (eid, cls, props, setters) in all {
            let meta_id = format!("{}::#meta:{}", self.ns, eid.strip_prefix(&format!("{}::", self.ns)).unwrap_or(&eid));
            live.insert(eid.clone());
            live.insert(meta_id.clone());
            if self.seen.get(&eid) != Some(&props) {
                for (k, v) in &props { if let Err(e) = self.peer.publish(&eid, k, v) { eprintln!("graphlink-render: cannot publish {eid}.{k} yet: {e}"); } }
                let meta = json!({"class": cls, "parents": [cls], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": setters.iter().map(|s| json!({"name": s, "prop": s})).collect::<Vec<_>>()});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-render: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid, props);
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-render: cannot retire {gone}: {e}"); } }
    }
}
