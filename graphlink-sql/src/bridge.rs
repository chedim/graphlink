//! The turn of the bridge: a query entity the seat creates is run against the file, and its result is published as props of the same entity.
use crate::peer::Peer;
use graphlink_core::draft::Drafts;
use graphlink_core::batch;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Map, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

pub struct Bridge {
    pub peer: Peer,
    pub ns: String,
    db: PathBuf,
    mode: String,
    busy_timeout_ms: Option<u64>,
    cache_statements: Option<usize>,
    /// the worker that owns the connection and its statement cache: queries go to it in order, results come back
    worker: Option<(Sender<(String, J, J, J)>, Receiver<(String, Vec<(String, J)>)>)>,
    /// the queries of the graph (name -> the props shown: the statement and, once it has run, its result)
    queries: BTreeMap<String, Vec<(String, J)>>,
    seen: HashMap<String, Vec<(String, J)>>,
    /// the queries the seat is making prop by prop (its door writes `sql`, then `params`, ...): run when a turn passes with no write to them
    drafts: Drafts,
}

/// The connection of the worker with its statement cache, and the counters of parses and reuses (the engine's `prepared` and `reused`).
struct Conn { cx: Option<Connection>, seen: HashSet<String>, prepared: u64, reused: u64 }

/// SQLite's busy handler for no timeout: retry for as long as the lock is held, sleeping a little more each time (to 50 ms).
fn wait_for_the_lock(tries: i32) -> bool { std::thread::sleep(Duration::from_millis((tries.max(1) as u64).min(50))); true }

fn epoch() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }
fn round3(x: f64) -> f64 { (x * 1000.0).round() / 1000.0 }

fn uri_encode(p: &str) -> String {
    let mut s = String::from("file:");
    for b in p.bytes() { if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { s.push(b as char); } else { s.push_str(&format!("%{b:02X}")); } }
    s.push_str("?immutable=1");
    s
}

fn bind(v: &J) -> rusqlite::types::Value {
    use rusqlite::types::Value as V;
    match v {
        J::Null => V::Null,
        J::Bool(b) => V::Integer(*b as i64),
        J::Number(n) => n.as_i64().map(V::Integer).unwrap_or_else(|| V::Real(n.as_f64().unwrap_or(f64::NAN))),
        J::String(s) => V::Text(s.clone()),
        other => V::Text(other.to_string()),      // a list or a dict goes in as JSON text
    }
}

fn cell(v: rusqlite::types::ValueRef<'_>) -> J {
    use rusqlite::types::ValueRef as R;
    match v {
        R::Null | R::Blob(_) => J::Null,
        R::Integer(i) => J::from(i),
        R::Real(f) => if f.is_finite() { J::from(f) } else { J::Null },
        R::Text(t) => J::String(String::from_utf8_lossy(t).into_owned()),
    }
}

impl Bridge {
    pub fn new(peer: Peer, ns: &str, db: PathBuf, mode: &str) -> Bridge { Bridge { peer, ns: ns.to_string(), db, mode: mode.to_string(), busy_timeout_ms: None, cache_statements: None, worker: None, queries: BTreeMap::new(), seen: HashMap::new(), drafts: Drafts::new() } }

    /// How long SQLite waits on a lock before a run fails (the owner's opt-in; left out it waits until the lock is free). Set before the first query.
    pub fn busy_timeout_ms(mut self, ms: Option<u64>) -> Bridge { self.busy_timeout_ms = ms; self }
    /// How many statement texts the cache holds (the owner's opt-in; left out it keeps every text). Set before the first query.
    pub fn cache_statements(mut self, n: Option<usize>) -> Bridge { self.cache_statements = n; self }

    /// The worker thread, started with the first query: it owns the connection, runs the queries one after the other, and sends each result back.
    fn worker(&mut self) -> &Sender<(String, J, J, J)> {
        if self.worker.is_none() {
            let (tx, rx) = channel::<(String, J, J, J)>();
            let (rtx, rrx) = channel::<(String, Vec<(String, J)>)>();
            let (db, mode, busy, cache) = (self.db.clone(), self.mode.clone(), self.busy_timeout_ms, self.cache_statements);
            std::thread::spawn(move || {
                let mut conn = Conn { cx: None, seen: HashSet::new(), prepared: 0, reused: 0 };
                while let Ok((name, sql, params, max_rows)) = rx.recv() {
                    let props = run(&db, &mode, busy, cache, &mut conn, &sql, &params, &max_rows);
                    if rtx.send((name, props)).is_err() { return; }
                }
            });
            self.worker = Some((tx, rrx));
        }
        &self.worker.as_ref().unwrap().0
    }

    pub fn tick(&mut self, _now: f64) -> Result<(), String> {
        let events = self.peer.poll()?;
        for e in &events {
            if let Some(w) = batch::writes(e) {
                let refused = w.run(self, Bridge::made, Bridge::apply, Bridge::discard);
                self.peer.reply(w.wid(), refused)?;
            }
        }
        self.make_drafts();
        if self.peer.is_open() { self.sync(); }
        if let Err(e) = self.peer.drive() { eprintln!("graphlink-sql: {e}"); }
        Ok(())
    }

    /// A statement of this query entity has run (a refused batch takes back only what it began).
    fn made(&self, id: &str) -> bool { id.strip_prefix(&format!("{}::Query:", self.ns)).is_some_and(|n| self.queries.contains_key(n)) }

    /// A refused batch takes back the statement it began: it does not run.
    fn discard(&mut self, id: &str) { if let Some(n) = id.strip_prefix(&format!("{}::Query:", self.ns)) { self.queries.remove(n); self.drafts.forget(n); } }

    /// One edit of the graph, made true in the world. `None` accepted; `Some(why)` is the refusal.
    fn apply(&mut self, id: &str, prop: &str, value: &J) -> Option<String> {
        let Some(name) = id.strip_prefix(&format!("{}::Query:", self.ns)).filter(|r| !r.is_empty()) else { return Some(format!("{id}: only {}::Query:<name> can be edited", self.ns)) };
        match (prop, value) {
            // the entity is removed from the graph: nothing in the database changes
            ("", J::Null) => { self.queries.remove(name); self.drafts.forget(name); None }
            // the entity is created: the statement runs
            ("", v) => {
                if self.queries.contains_key(name) { return Some(format!("refused: {id} exists: delete it and create it again to run it again")); }
                self.run(name, v.get("props").cloned().unwrap_or(J::Null));
                None
            }
            // written prop by prop (the seat's door makes an entity so): kept, the statement runs when the writes are over
            (p @ ("sql" | "params" | "max_rows"), v) if !self.queries.contains_key(name) => { self.drafts.write(name, p, v); None }
            _ => Some(format!("{id}.{prop} is not writable: create the entity to run a statement, delete it to remove it")),
        }
    }

    /// The statement of a query entity runs (on the worker); its props are shown as they are.
    fn run(&mut self, name: &str, p: J) {
        let get = |k: &str| p.get(k).cloned().unwrap_or(J::Null);
        self.queries.insert(name.to_string(), vec![("sql".into(), get("sql")), ("params".into(), get("params")), ("max_rows".into(), get("max_rows"))]);
        let _ = self.worker().send((name.to_string(), get("sql"), get("params"), get("max_rows")));
    }

    /// The queries written prop by prop in an earlier turn and not since run now, once, with what was written (a missing `sql` is the entity's `error`, as a refusal cannot be said any more).
    fn make_drafts(&mut self) {
        for (name, props) in self.drafts.ready() { self.run(&name, J::Object(props)); }
    }

    fn sync(&mut self) {
        if let Some((_, rx)) = &self.worker {
            while let Ok((name, props)) = rx.try_recv() { if let Some(q) = self.queries.get_mut(&name) { *q = props; } }   // a result of a query that was removed meanwhile is dropped
        }
        let mut live: HashSet<String> = HashSet::new();
        let mut seen: HashMap<String, Vec<(String, J)>> = HashMap::new();
        for (name, props) in &self.queries {
            let eid = format!("{}::Query:{name}", self.ns);
            live.insert(eid.clone());
            let meta_id = meta_id(&self.ns, &eid);
            live.insert(meta_id.clone());
            if self.seen.get(&eid) != Some(props) {
                for (k, v) in props { if let Err(e) = self.peer.publish(&eid, k, v) { eprintln!("graphlink-sql: cannot publish {eid}.{k} yet: {e}"); } }
                let meta = json!({"class": "Query", "parents": ["Query"], "properties": props.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), "getters": [], "setters": []});
                if let Err(e) = self.peer.publish(&meta_id, "meta", &meta) { eprintln!("graphlink-sql: cannot publish {meta_id} yet: {e}"); }
            }
            seen.insert(eid, props.clone());
        }
        self.seen = seen;
        for gone in self.peer.nodes().into_iter().filter(|n| !live.contains(n)) { if let Err(e) = self.peer.retire(&gone) { eprintln!("graphlink-sql: cannot retire {gone}: {e}"); } }
    }
}

/// `<ns>::#meta:Query:<name>` for `<ns>::Query:<name>`: the names of a node as the seat reads them.
fn meta_id(ns: &str, eid: &str) -> String { format!("{ns}::#meta:{}", eid.strip_prefix(&format!("{ns}::")).unwrap_or(eid)) }

fn open(db: &std::path::Path, mode: &str, busy: Option<u64>) -> Result<Connection, String> {
    let name = db.to_string_lossy().to_string();
    let cx = if mode == "ro" {
        Connection::open_with_flags(uri_encode(&name), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX)
    } else {
        Connection::open_with_flags(&name, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
    }.map_err(|e| format!("{name}: {e}"))?;
    match busy {
        Some(ms) => cx.busy_timeout(Duration::from_millis(ms)),
        None => cx.busy_handler(Some(wait_for_the_lock)),
    }.map_err(|e| format!("{name}: {e}"))?;
    if mode == "ro" { cx.execute_batch("PRAGMA query_only = 1").map_err(|e| format!("{name}: {e}"))?; }
    cx.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(())).map_err(|e| format!("{name}: {e}"))?;   // a file that is no database fails here
    Ok(cx)
}

/// The statement and its result as the props of the entity. A statement that is refused or fails shows `status: error` and `error`.
#[allow(clippy::too_many_arguments)]
fn run(db: &std::path::Path, mode: &str, busy: Option<u64>, cache: Option<usize>, conn: &mut Conn, sql: &J, params: &J, max_rows: &J) -> Vec<(String, J)> {
    let (started, clock) = (epoch(), std::time::Instant::now());
    let mut props: Vec<(String, J)> = vec![("sql".into(), sql.clone()), ("params".into(), params.clone()), ("max_rows".into(), max_rows.clone())];
    let outcome = execute(db, mode, busy, cache, conn, sql, params, max_rows);
    let mut res: Vec<(String, J)> = vec![];
    match outcome {
        Ok((columns, rows, changes, truncated)) => {
            res.push(("status".into(), json!("ok")));
            res.push(("columns".into(), json!(columns)));
            res.push(("rows".into(), J::Array(rows)));
            res.push(("rows_affected".into(), json!(changes)));
            res.push(("truncated".into(), json!(truncated)));
            res.push(("error".into(), J::Null));
        }
        Err(why) => {
            res.push(("status".into(), json!("error")));
            for k in ["columns", "rows"] { res.push((k.into(), J::Array(vec![]))); }
            res.push(("rows_affected".into(), json!(0)));
            res.push(("truncated".into(), json!(false)));
            res.push(("error".into(), json!(why)));
        }
    }
    res.push(("started".into(), json!(round3(started))));
    res.push(("finished".into(), json!(round3(epoch()))));
    res.push(("ms".into(), json!(clock.elapsed().as_millis() as u64)));
    res.push(("prepared".into(), json!(conn.prepared)));
    res.push(("reused".into(), json!(conn.reused)));
    props.extend(res);
    props
}

#[allow(clippy::too_many_arguments)]
fn execute(db: &std::path::Path, mode: &str, busy: Option<u64>, cache: Option<usize>, conn: &mut Conn, sql: &J, params: &J, max_rows: &J) -> Result<(Vec<String>, Vec<J>, usize, bool), String> {
    let sql = sql.as_str().filter(|s| !s.trim().is_empty()).ok_or("refused: `sql` is one statement, text, with ? for each argument")?;
    let args: Vec<J> = match params { J::Null => vec![], J::Array(a) => a.clone(), other => return Err(format!("refused: params must be a list of values bound to the ? of the statement (it was {other}); the statement text is never changed by them")) };
    let max: Option<usize> = match max_rows { J::Null => None, v => Some(v.as_u64().ok_or_else(|| format!("refused: max_rows must be a whole number, 0 or more (it was {v}); leave it out to take every row"))? as usize) };
    if conn.cx.is_none() {
        let cx = open(db, mode, busy)?;
        cx.set_prepared_statement_cache_capacity(cache.map_or(usize::MAX / 2, |n| n + 1));
        conn.cx = Some(cx);
    }
    let cx = conn.cx.as_ref().unwrap();
    // `prepared` counts the parses and `reused` the runs from the cache (the engine's receipt); a flush at the opt-in size keeps the counters true
    if conn.seen.insert(sql.to_string()) {
        if let Some(n) = cache { if conn.seen.len() > n { cx.flush_prepared_statement_cache(); conn.seen.clear(); conn.seen.insert(sql.to_string()); } }
        conn.prepared += 1;
    } else { conn.reused += 1; }
    let mut stmt = match cx.prepare_cached(sql) { Ok(s) => s, Err(e) => { conn.seen.remove(sql); return Err(e.to_string()); } };
    if stmt.parameter_count() != args.len() { return Err(format!("the statement takes {} argument(s), got {}", stmt.parameter_count(), args.len())); }
    let names: Vec<String> = stmt.column_names().into_iter().map(String::from).collect();
    let writes = !stmt.readonly();
    let bound: Vec<rusqlite::types::Value> = args.iter().map(bind).collect();
    let (mut rows, mut truncated) = (vec![], false);
    let before = cx.total_changes();
    {
        let mut r = stmt.query(rusqlite::params_from_iter(bound.iter())).map_err(|e| e.to_string())?;
        while let Some(row) = r.next().map_err(|e| e.to_string())? {
            if let Some(n) = max { if rows.len() >= n { truncated = true; break; } }
            let mut m = Map::new();
            for (i, n) in names.iter().enumerate() { m.insert(n.clone(), cell(row.get_ref(i).map_err(|e| e.to_string())?)); }
            rows.push(J::Object(m));
        }
    }
    drop(stmt);
    let changes = if writes { (cx.total_changes() - before) as usize } else { 0 };
    Ok((names, rows, changes, truncated))
}
