//! The dish: petri's idea in cliffhanger text. Objects are dicts; a funclet is patterns (`user(inQueue)`: a name and the fields an object must have), an optional guard and lines;
//! when an object arrives, EVERY funclet that can take it is a candidate and ONE is chosen at random, weighted by the number of copies of each (the soup's selection).
//! The chosen funclet runs its lines, loses a copy (unless a line says `this`), and is gone at zero. All dice come from one seeded generator and every pick is logged
//! with its candidates and its draw, so a run can be replayed from the seed and the arrivals.
//!
//! The lines (values and guards are cliffhanger expressions over the bound objects, each a dict with its `id`):
//!   `a.f = <expr>`   set a field          `unset a.f`   consume a field          `delete a`   remove the object
//!   `new <expr>`     a dict makes a new object (it arrives like any other)         `this`   keep this funclet's copy
use serde_json::{Map, Value as J};
use std::collections::{BTreeMap, VecDeque};

/// `user(inQueue)`: the name the funclet's lines use for the object, and the fields (present and not null) an object needs to be taken by it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern { pub name: String, pub fields: Vec<String> }

#[derive(Clone, Debug, PartialEq)]
pub struct Funclet { pub id: String, pub patterns: Vec<Pattern>, pub guard: Option<String>, pub lines: Vec<String>, pub copies: u64 }

impl Funclet {
    pub fn new(id: &str, patterns: Vec<Pattern>, lines: &[&str], copies: u64) -> Funclet {
        Funclet { id: id.into(), patterns, guard: None, lines: lines.iter().map(|s| s.to_string()).collect(), copies }
    }
    pub fn with_guard(mut self, guard: &str) -> Funclet { self.guard = Some(guard.into()); self }
}

/// One selection: the object that arrived, who could take it (id, copies), the draw in [0, 1) and who was chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick { pub n: u64, pub object: String, pub candidates: Vec<(String, u64)>, pub draw: f64, pub chosen: String }

/// A funclet ran on an object (`error`: a line failed, the funclet kept its copy and the objects keep what earlier lines did).
#[derive(Clone, Debug, PartialEq)]
pub struct Ran { pub funclet: String, pub object: String, pub error: Option<String> }

enum Line { Set(String, String, String), Unset(String, String), Delete(String), New(String), This }

fn parse_line(src: &str) -> Result<Line, String> {
    let s = src.trim();
    let name = |t: &str| -> Result<String, String> {
        if !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || c == '_') { Ok(t.to_string()) } else { Err(format!("`{t}` is not a name in `{src}`")) }
    };
    if s == "this" { return Ok(Line::This); }
    if let Some(r) = s.strip_prefix("delete ") { return Ok(Line::Delete(name(r.trim())?)); }
    if let Some(r) = s.strip_prefix("unset ") {
        let (o, f) = r.trim().split_once('.').ok_or_else(|| format!("`unset` takes `object.field`: `{src}`"))?;
        return Ok(Line::Unset(name(o)?, name(f)?));
    }
    if let Some(r) = s.strip_prefix("new ") { check_expr(r)?; return Ok(Line::New(r.trim().to_string())); }
    if let Some((l, r)) = s.split_once(" = ") {
        let (o, f) = l.trim().split_once('.').ok_or_else(|| format!("an assignment is `object.field = value`: `{src}`"))?;
        check_expr(r)?;
        return Ok(Line::Set(name(o)?, name(f)?, r.trim().to_string()));
    }
    Err(format!("`{src}` is not a line (a.f = <expr> | unset a.f | delete a | new <expr> | this)"))
}

fn check_expr(src: &str) -> Result<(), String> { cliffvm::expr::parse(src).map(|_| ()).map_err(|e| format!("`{src}`: {e}")) }

fn eval(src: &str, env: &Map<String, J>) -> Result<J, String> {
    let out = cliffvm::evaluate_json(src, &J::Object(env.clone()).to_string())?;
    serde_json::from_str(&out).map_err(|e| e.to_string())
}

fn truthy(v: &J) -> bool { !matches!(v, J::Null | J::Bool(false)) && v != &J::from(0) && v != &J::from(0.0) && v != &J::from("") }

pub struct Dish {
    objects: BTreeMap<String, Map<String, J>>,
    pending: VecDeque<String>,
    funclets: Vec<Funclet>,
    rng: u64,
    picks: Vec<Pick>,
    made: u64,
    /// the picks ever made (the log keeps only the last `PICK_LOG`)
    pick_count: u64,
}

/// How many picks the dish keeps to be read; older ones are dropped (the count goes on).
pub const PICK_LOG: usize = 200;

impl Dish {
    pub fn new(seed: u64) -> Dish { Dish { objects: BTreeMap::new(), pending: VecDeque::new(), funclets: Vec::new(), rng: seed, picks: Vec::new(), made: 0, pick_count: 0 } }

    /// splitmix64: a float in [0, 1) from 53 bits; the whole dish's randomness, so a seed replays a run.
    fn draw(&mut self) -> f64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn add_object(&mut self, id: &str, props: Map<String, J>) { self.objects.insert(id.to_string(), props); self.pending.push_back(id.to_string()); }

    pub fn try_add_funclet(&mut self, f: Funclet) -> Result<(), String> {
        if f.patterns.is_empty() { return Err(format!("funclet {}: no pattern", f.id)); }
        if let Some(g) = &f.guard { check_expr(g)?; }
        for l in &f.lines { parse_line(l).map_err(|e| format!("funclet {}: {e}", f.id))?; }
        self.funclets.retain(|g| g.id != f.id);
        self.funclets.push(f);
        Ok(())
    }
    pub fn add_funclet(&mut self, f: Funclet) { let id = f.id.clone(); if let Err(e) = self.try_add_funclet(f) { panic!("add_funclet {id}: {e}"); } }

    pub fn object(&self, id: &str) -> Option<&Map<String, J>> { self.objects.get(id) }
    pub fn objects(&self) -> Vec<(String, Map<String, J>)> { self.objects.iter().map(|(k, v)| (k.clone(), v.clone())).collect() }
    pub fn funclet(&self, id: &str) -> Option<&Funclet> { self.funclets.iter().find(|f| f.id == id) }
    pub fn picks(&self) -> &[Pick] { &self.picks }
    pub fn funclets(&self) -> &[Funclet] { &self.funclets }
    pub fn pick_count(&self) -> u64 { self.pick_count }

    fn has(o: &Map<String, J>, fields: &[String]) -> bool { fields.iter().all(|f| o.get(f).map_or(false, |v| !v.is_null())) }

    /// The env of a binding: each pattern's name is its object as a dict, with the `id`.
    fn env(&self, f: &Funclet, bound: &[String]) -> Map<String, J> {
        let mut env = Map::new();
        for (p, id) in f.patterns.iter().zip(bound) {
            let mut o = self.objects.get(id).cloned().unwrap_or_default();
            o.insert("id".into(), J::String(id.clone()));
            env.insert(p.name.clone(), J::Object(o));
        }
        env
    }

    /// The first binding (objects in id order) in which the arrival takes one pattern and every other pattern has its own other object, and the guard holds.
    fn bind(&self, f: &Funclet, arrival: &str) -> Option<Vec<String>> {
        let a = self.objects.get(arrival)?;
        for at in 0..f.patterns.len() {
            if !Self::has(a, &f.patterns[at].fields) { continue; }
            let mut bound: Vec<Option<String>> = vec![None; f.patterns.len()];
            bound[at] = Some(arrival.to_string());
            let mut ok = true;
            for (i, p) in f.patterns.iter().enumerate() {
                if i == at { continue; }
                let used: Vec<&String> = bound.iter().flatten().collect();
                match self.objects.iter().find(|(id, o)| !used.contains(id) && Self::has(o, &p.fields)) {
                    Some((id, _)) => bound[i] = Some(id.clone()),
                    None => { ok = false; break; }
                }
            }
            if !ok { continue; }
            let bound: Vec<String> = bound.into_iter().flatten().collect();
            if let Some(g) = &f.guard {
                match eval(g, &self.env(f, &bound)) { Ok(v) if truthy(&v) => {} _ => continue }
            }
            return Some(bound);
        }
        None
    }

    /// One step: every object that has arrived since the last one is offered to the funclets, in arrival order. An object with no funclet to take it waits in the dish for a partner.
    pub fn step(&mut self) -> Vec<Ran> {
        let arrivals: Vec<String> = self.pending.drain(..).collect();
        let mut ran = Vec::new();
        for id in arrivals {
            if !self.objects.contains_key(&id) { continue; }
            let cands: Vec<(usize, Vec<String>)> = self.funclets.iter().enumerate()
                .filter(|(_, f)| f.copies > 0)
                .filter_map(|(i, f)| self.bind(f, &id).map(|b| (i, b))).collect();
            if cands.is_empty() { continue; }
            let total: u64 = cands.iter().map(|(i, _)| self.funclets[*i].copies).sum();
            let draw = self.draw();
            let mut acc = 0u64;
            let mut at = cands.len() - 1;
            for (k, (i, _)) in cands.iter().enumerate() {
                acc += self.funclets[*i].copies;
                if (acc as f64) > draw * total as f64 { at = k; break; }
            }
            let (fi, bound) = cands[at].clone();
            let fid = self.funclets[fi].id.clone();
            self.pick_count += 1;
            self.picks.push(Pick { n: self.pick_count, object: id.clone(), candidates: cands.iter().map(|(i, _)| (self.funclets[*i].id.clone(), self.funclets[*i].copies)).collect(), draw, chosen: fid.clone() });
            if self.picks.len() > PICK_LOG { self.picks.remove(0); }
            let result = self.run(fi, &bound);
            ran.push(Ran { funclet: fid, object: id, error: result.err() });
        }
        ran
    }

    fn run(&mut self, fi: usize, bound: &[String]) -> Result<(), String> {
        let f = self.funclets[fi].clone();
        let mut keep = false;
        for src in &f.lines {
            match parse_line(src)? {
                Line::This => keep = true,
                Line::Delete(n) => { let id = self.id_of(&f, bound, &n)?; self.objects.remove(&id); }
                Line::Unset(n, field) => { let id = self.id_of(&f, bound, &n)?; if let Some(o) = self.objects.get_mut(&id) { o.remove(&field); } }
                Line::Set(n, field, expr) => {
                    let id = self.id_of(&f, bound, &n)?;
                    let v = eval(&expr, &self.env(&f, bound)).map_err(|e| format!("`{src}`: {e}"))?;
                    if let Some(o) = self.objects.get_mut(&id) { o.insert(field, v); }
                }
                Line::New(expr) => {
                    let v = eval(&expr, &self.env(&f, bound)).map_err(|e| format!("`{src}`: {e}"))?;
                    let J::Object(m) = v else { return Err(format!("`{src}`: `new` takes a dict")) };
                    self.made += 1;
                    let nid = format!("{}-{}", f.id, self.made);
                    self.add_object(&nid, m);
                }
            }
        }
        // an object with nothing left but its id has had all its data consumed: it is gone
        let empty: Vec<String> = bound.iter().filter(|id| self.objects.get(*id).map_or(false, |o| o.is_empty())).cloned().collect();
        for id in empty { self.objects.remove(&id); }
        if !keep {
            let g = &mut self.funclets[fi];
            g.copies -= 1;
            if g.copies == 0 { let gone = g.id.clone(); self.funclets.retain(|x| x.id != gone); }
        }
        Ok(())
    }

    fn id_of(&self, f: &Funclet, bound: &[String], name: &str) -> Result<String, String> {
        f.patterns.iter().position(|p| p.name == name).map(|i| bound[i].clone()).ok_or_else(|| format!("funclet {}: no pattern is named `{name}`", f.id))
    }
}
