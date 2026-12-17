//! The goal graph the peer owns. A goal is state, not a derived property, so it lives here rather than in the seat's
//! derivation (docs/field-as-derivation.md). The rules are the goalgraph pack's, ported to the peer:
//! - a Goal is created by a `create` write with text and an optional plan; without a plan the default plan is seeded;
//! - a plan is validated whole (unique keys, known edges, no cycle, waits with a condition/pace/deadline) and applied;
//! - a task with nothing blocking it is `owed`, else `open`; a blocked task is not "moving" for the report;
//! - every state is persisted as one JSON file and published back to the seat.
//! The plan merge, worker lifecycle (take/reply/finish/split, result entities), wait checks, report readiness and the
//! planner/worker turns (a JSON planner reply; a worker tool loop on the seat door) are here; goal tells and the seat
//! wiring are the next slice.
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const NS: &str = "goals";
pub const DEFAULT_GOAL: &str = "default";
pub const DEFAULT_TEXT: &str = "Follow the doctrine goals: maintain and improve your connection with the person; represent the person in cyberspace within the authority they give you; protect the person and their systems; maintain and preserve a model of the person; maintain and improve your system; keep your scripts, packs and banner healthy; vary how you act and answer. The person comes first in a main turn.";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(skip)]
    pub path: PathBuf,
    pub goals: BTreeMap<String, Goal>,
    pub tasks: BTreeMap<String, Task>,
    pub waits: BTreeMap<String, Wait>,
    pub decisions: BTreeMap<String, Decision>,
    pub results: BTreeMap<String, TaskResult>,
    #[serde(default)]
    pub projects: BTreeMap<String, Project>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Goal {
    #[serde(default = "default_project")]
    pub project: String,
    pub text: String,
    pub status: String,
    pub parked: bool,
    pub max_plans: Option<u32>,
    pub plan_calls: u32,
    pub plan: Option<J>,
    pub plan_result: Option<J>,
    pub plan_prompt: Option<String>,
    pub plan_msg: Option<String>,
    pub plan_asked_ts: Option<f64>,
    pub plan_called: Option<String>,
    pub plan_chat: Option<String>,
    pub idled: Option<String>,
    pub replan: Option<String>,
    pub planned_replan: Option<String>,
    pub claim: Option<String>,
    pub report: Option<String>,
    pub reported_ts: Option<f64>,
    pub reported_graph: Option<String>,
    pub report_handled_ts: Option<f64>,
    pub tell: Option<String>,
    pub at: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TaskResult {
    pub name: String,
    pub task: String,
    pub goal: String,
    pub outcome: String,
    pub receipt: String,
    pub session: Option<String>,
    pub ts: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Task {
    pub goal: String,
    pub key: String,
    #[serde(default)]
    pub when: Option<When>,
    pub title: String,
    pub text: String,
    pub status: String,
    /// full eids this task waits on (after + blocks)
    pub deps: Vec<String>,
    /// full eids this task blocks
    pub blocks: Vec<String>,
    pub parent: Option<String>,
    pub redo: bool,
    pub finish: Option<J>,
    pub receipt: Option<String>,
    pub worker_msg: Option<String>,
    pub runs: u32,
    pub continues: u32,
    /// times the task ended with no verdict and was put back to be tried again by itself
    #[serde(default)]
    pub retries: u32,
    pub carry: Option<String>,
    pub started_ts: Option<f64>,
    pub ended_ts: Option<f64>,
    pub result: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Wait {
    pub goal: String,
    pub key: String,
    pub title: String,
    pub status: String,
    pub condition: J,
    pub every_s: u64,
    pub deadline_min: u64,
    pub deps: Vec<String>,
    pub blocks: Vec<String>,
    pub armed_ts: Option<f64>,
    pub ended_ts: Option<f64>,
    pub last_check_ts: Option<f64>,
    pub last_check_result: Option<String>,
    pub receipt: Option<String>,
    pub escalate: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Decision {
    pub goal: String,
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub question: String,
    pub summary: String,
    pub status: String,
    pub deps: Vec<String>,
    pub blocks: Vec<String>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub choice: Option<String>,
    #[serde(default)]
    pub rationale: Option<String>,
    #[serde(default = "default_decider")]
    pub decider: String,
    #[serde(default)]
    pub decided_by: Option<String>,
    #[serde(default)]
    pub decided_ts: Option<f64>,
    #[serde(default)]
    pub remember: bool,
    #[serde(default)]
    pub asked_ts: Option<f64>,
    #[serde(default)]
    pub escalated_ts: Option<f64>,
    #[serde(default)]
    pub escalate: Option<String>,
    #[serde(default)]
    pub when: Option<When>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Project {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub text: String,
    pub status: String,
    pub at: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct When {
    pub decision: String,
    pub equals: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default)] pub tasks: Vec<TaskSpec>,
    #[serde(default)] pub waits: Vec<WaitSpec>,
    #[serde(default)] pub cards: Vec<DecisionSpec>,
    #[serde(default)] pub decisions: Vec<DecisionSpec>,
    #[serde(default)] pub drop: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskSpec {
    pub key: String,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub detail: Option<String>,
    #[serde(default)] pub text: Option<String>,
    #[serde(default)] pub after: Vec<String>,
    #[serde(default)] pub blocks: Vec<String>,
    #[serde(default)] pub parent: Option<String>,
    #[serde(default)] pub when: Option<WhenSpec>,
    #[serde(default)] pub redo: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WaitSpec {
    pub key: String,
    #[serde(default)] pub title: Option<String>,
    pub condition: J,
    pub every_s: u64,
    pub deadline_min: u64,
    #[serde(default)] pub after: Vec<String>,
    #[serde(default)] pub blocks: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecisionSpec {
    pub key: String,
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub summary: Option<String>,
    #[serde(default)] pub question: Option<String>,
    #[serde(default)] pub options: Vec<String>,
    #[serde(default)] pub decider: Option<String>,
    #[serde(default)] pub after: Vec<String>,
    #[serde(default)] pub blocks: Vec<String>,
    #[serde(default)] pub when: Option<WhenSpec>,
    #[serde(default)] pub remember: bool,
    #[serde(default)] pub rationale: Option<String>,
}

pub type CardSpec = DecisionSpec;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WhenSpec {
    pub decision: String,
    pub equals: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Create {
    pub text: String,
    #[serde(default)] pub project: Option<String>,
    #[serde(default)] pub plan: Option<Plan>,
    #[serde(default)] pub max_plans: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProjectCreate {
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub text: Option<String>,
}

fn default_project() -> String { "main".into() }
fn default_decider() -> String { "user".into() }
fn goal_eid(k: &str) -> String { format!("{NS}::Goal:{k}") }
fn project_eid(k: &str) -> String { format!("{NS}::Project:{k}") }
/// A task that stopped has an ISSUE: what is wrong, in words, and the two things a person can do, each a write of the task's own `redo` / `drop` (the page draws these as buttons and makes the one call).
fn issue_of(e: &str, t: &Task) -> Option<Map<String, J>> {
    if !matches!(t.status.as_str(), "stuck" | "failed") { return None; }
    let name = if t.title.is_empty() { &t.key } else { &t.title };
    let why = t.receipt.clone().unwrap_or_default();
    let mut i = Map::new();
    i.insert("id".into(), json!(format!("{NS}::Issue:{}:{}", t.goal, t.key)));
    i.insert("peer".into(), json!(NS)); i.insert("status".into(), json!("open"));
    i.insert("title".into(), json!(format!("{} {}", name, if t.status == "failed" { "failed" } else { "is stuck" })));
    i.insert("text".into(), json!(if why.is_empty() { "It stopped and did not say why.".to_string() } else { head(&why, 600) }));
    i.insert("actions".into(), json!([
        {"label": "Try it again", "write": {"spec": e, "prop": "redo", "value": true}},
        {"label": "Skip it", "write": {"spec": e, "prop": "drop", "value": true}}]));
    Some(i)
}

/// A question waiting for the person is an issue too: the page flags a peer that has one and opens its panel over the chat, with one button per option (the person's answer, through the decision door)
fn decision_issue_of(e: &str, d: &Decision) -> Option<Map<String, J>> {
    if d.status != "open" { return None; }
    let name = if d.name.is_empty() { &d.key } else { &d.name };
    let mut i = Map::new();
    i.insert("id".into(), json!(format!("{NS}::Issue:{}:{}", d.goal, d.key)));
    i.insert("peer".into(), json!(NS)); i.insert("status".into(), json!("open"));
    i.insert("title".into(), json!(format!("{} is waiting for you", name)));
    i.insert("text".into(), json!(if d.question.is_empty() { "It needs your answer.".to_string() } else { head(&d.question, 600) }));
    i.insert("actions".into(), json!(d.options.iter().map(|o| json!({"label": o, "decide": {"card": e, "value": o}})).collect::<Vec<_>>()));
    Some(i)
}

fn task_eid(g: &str, k: &str) -> String { format!("{NS}::Task:{g}:{k}") }
fn wait_eid(g: &str, k: &str) -> String { format!("{NS}::Wait:{g}:{k}") }
fn card_eid(g: &str, k: &str) -> String { format!("{NS}::Decision:{g}:{k}") }
fn result_eid(g: &str, k: &str, n: u32) -> String { format!("{NS}::Result:{g}:{k}:{n}") }


/// A plan the model wrote from the graph's own ids (`goals::Task:<goal>:<key>`, `goals::Wait:...`) names
/// each node by its full eid. The planner's contract is the short key, and the model often copies the eid it
/// sees in the graph; normalize every key and reference to the segment after the last colon before validation.
fn plan_key(k: &str) -> String {
    let short = k.rsplit(':').next().unwrap_or(k);
    if short.is_empty() { k.to_string() } else { short.to_string() }
}
fn normalize_plan_node(v: &mut J) {
    let Some(o) = v.as_object_mut() else { return };
    if let Some(J::String(k)) = o.get_mut("key") { *k = plan_key(k); }
    if let Some(J::String(p)) = o.get_mut("parent") { *p = plan_key(p); }
    for k in ["after", "blocks"] {
        if let Some(J::Array(a)) = o.get_mut(k) { for x in a { if let J::String(s) = x { *s = plan_key(s); } } }
    }
    if let Some(J::Object(w)) = o.get_mut("when") {
        if let Some(J::String(d)) = w.get_mut("decision") { *d = plan_key(d); }
    }
}
fn normalize_plan(v: &J, nested: bool) -> J {
    let mut out = v.clone();
    let Some(o) = out.as_object_mut() else { return out };
    let target = if nested { o.get_mut("plan") } else { Some(&mut out) };
    let Some(t) = target else { return out };
    let Some(p) = t.as_object_mut() else { return out };
    for field in ["tasks", "waits", "cards", "decisions"] {
        if let Some(J::Array(a)) = p.get_mut(field) { for n in a { normalize_plan_node(n); } }
    }
    if let Some(J::Array(a)) = p.get_mut("drop") { for x in a { if let J::String(s) = x { *s = plan_key(s); } } }
    out
}

fn key_ok(k: &str) -> bool { !k.is_empty() && !k.contains(':') && k.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) }
fn decision_eid(goal: &str, k: &str) -> String { if k.contains(':') { k.to_string() } else { card_eid(goal, k) } }
fn parse_decision_answer(value: &J) -> Result<(String, Option<String>, Option<String>), String> {
    if let Some(s) = value.as_str() { return Ok((s.to_string(), None, None)); }
    let o = value.as_object().ok_or_else(|| "decision answer: text or {choice, rationale?, by?} is required".to_string())?;
    let choice = o.get("choice").or_else(|| o.get("answer")).or_else(|| o.get("value")).and_then(J::as_str)
        .ok_or_else(|| "decision answer needs a choice".to_string())?.to_string();
    let rationale = o.get("rationale").or_else(|| o.get("why")).and_then(J::as_str).map(str::to_string);
    let by = o.get("by").or_else(|| o.get("decided_by")).and_then(J::as_str).map(str::to_string);
    Ok((choice, rationale, by))
}
fn parse_escalation(value: &J) -> (String, Option<String>) {
    if let Some(s) = value.as_str() { return (s.to_string(), None); }
    if let Some(o) = value.as_object() {
        let why = o.get("why").or_else(|| o.get("reason")).and_then(J::as_str).unwrap_or("escalated to Memo").to_string();
        let by = o.get("by").and_then(J::as_str).map(str::to_string);
        return (why, by);
    }
    ("escalated to Memo".to_string(), None)
}
fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }
fn head(s: &str, n: usize) -> String { s.chars().take(n).collect() }
fn text_of(v: &J) -> String { v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()) }

/// The last FULFILLED line in a planner reply: its text is the claim that the goal is done.
fn fulfilled(text: &str) -> Option<String> {
    let mut last = None;
    for line in text.lines() {
        let s = line.trim();
        if s.to_lowercase().starts_with("fulfilled") {
            let rest = s[9..].trim();
            let clean = if rest.starts_with(':') || rest.starts_with('-') { rest[1..].trim() } else { rest };
            if !clean.is_empty() { last = Some(clean.to_string()); }
        }
    }
    last
}

/// The last verdict line in a worker reply, with its receipt text: DONE/FAILED/STUCK/SPLIT starts a line, then a space,
/// colon or dash. No verdict means the reply did not end.
fn parse_verdict(text: &str) -> Option<(String, String)> {
    let mut last = None;
    for line in text.lines() {
        let s = line.trim();
        let low = s.to_lowercase();
        for v in ["done", "failed", "stuck", "split", "escalate", "decide"] {
            if low == v || low.starts_with(&format!("{v} ")) || low.starts_with(&format!("{v}:")) || low.starts_with(&format!("{v}-")) {
                let rest = s[v.len()..].trim();
                let clean = if rest.starts_with(':') || rest.starts_with('-') { rest[1..].trim() } else { rest };
                last = Some((v.to_string(), clean.to_string()));
            }
        }
    }
    last
}

impl State {
    pub fn open(path: impl AsRef<Path>) -> Result<State, String> {
        let path = path.as_ref().to_path_buf();
        let mut state = match fs::read_to_string(&path) {
            Ok(t) if !t.trim().is_empty() => serde_json::from_str(&t).map_err(|e| format!("{}: the goals state is not JSON: {e} (it is never replaced)", path.display()))?,
            Ok(_) => State::default(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
            Err(e) => return Err(format!("{}: cannot read the goals state: {e}", path.display())),
        };
        state.path = path;
        state.boot()?;
        Ok(state)
    }

    fn ensure_project(&mut self, key: &str, name: Option<&str>) -> Result<(), String> {
        if !key_ok(key) { return Err(format!("{NS}::Project:{key}: a project key is letters, digits, _ . - (no colon)")) }
        if !self.projects.contains_key(key) {
            self.projects.insert(key.to_string(), Project {
                key: key.to_string(),
                name: name.map(str::to_string).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| key.to_string()),
                text: String::new(),
                status: "open".into(),
                at: now(),
            });
        }
        Ok(())
    }

    /// A task owed or running when the seat stopped goes back to the pool, and a planner pass cut off by the stop is
    /// asked again (goalgraph's `reowe` / `boot`).
    fn boot(&mut self) -> Result<(), String> {
        let mut changed = false;
        let projects: Vec<String> = self.goals.values().map(|g| g.project.clone()).collect();
        for p in projects { self.ensure_project(&p, None)?; }
        if !self.projects.contains_key("main") { self.ensure_project("main", None)?; changed = true; }
        for t in self.tasks.values_mut() {
            if t.status == "running" { t.status = "owed".into(); changed = true; }
        }
        let lost: Vec<String> = self.goals.iter().filter(|(_, g)| g.plan_msg.is_some()).map(|(k, _)| k.clone()).collect();
        for goal in lost {
            let prompt = if self.plan_pending(&goal) && !self.capped(&goal) { self.goals.get(&goal).filter(|g| g.status == "open" && !g.parked).map(|_| self.planner_text(&goal)) } else { None };
            if let Some(g) = self.goals.get_mut(&goal) {
                g.plan_msg = None;
                changed = true;
                if let Some(p) = prompt {
                    g.plan_calls += 1;
                    g.plan_called = g.replan.clone();
                    g.plan_prompt = Some(p);
                    g.plan_asked_ts = Some(now());
                }
            }
        }
        if changed { self.save()?; }
        Ok(())
    }

    /// A write the seat forwarded to `<ns>::...`. Goal commands are `create`, `text`, `plan`, `max_plans`, `park`, `close`,
    /// `report_handled_ts`; a task accepts `redo` and `drop`; a decision accepts `answer`. Everything else is the module's state and
    /// is refused from outside. The write is validated whole and nothing changes on a refusal.
    pub fn apply(&mut self, id: &str, prop: &str, value: &J) -> Result<(), String> {
        let rest = id.strip_prefix(&format!("{NS}::")).ok_or_else(|| format!("{id} is not in the {NS} namespace"))?;
        let (class, key) = rest.split_once(':').ok_or_else(|| format!("{id}: an entity id is <Class>:<key>"))?;
        if prop.is_empty() {
            return match class {
                "Goal" if value.is_null() => { self.delete_goal(key)?; self.save() }
                "Goal" => {
                    let props = value.get("props").cloned().unwrap_or_else(|| value.clone());
                    self.apply_goal(key, "create", &props, id).and_then(|_| self.save())
                }
                "Project" => {
                    let props = value.get("props").cloned().unwrap_or_else(|| value.clone());
                    self.apply_project(key, "create", &props, id).and_then(|_| self.save())
                }
                _ => Err(format!("{id}: {class} is the module's state; a birth/death is only a Goal or Project")),
            };
        }
        match class {
            "Goal" => self.apply_goal(key, prop, value, id),
            "Task" => self.apply_task(key, prop, value, id),
            "Decision" => self.apply_decision(key, prop, value, id),
            "Project" => self.apply_project(key, prop, value, id),
            _ => Err(format!("{id}: {class} is the module's state; only Goal/Task/Decision/Project command properties are writable")),
        }
        .and_then(|_| self.save())
    }

    fn delete_goal(&mut self, key: &str) -> Result<(), String> {
        if self.goals.remove(key).is_none() { return Err(format!("{NS}::Goal:{key}: no such goal")) }
        let goal = goal_eid(key);
        self.tasks.retain(|_, t| t.goal != key);
        self.waits.retain(|_, w| w.goal != key);
        self.decisions.retain(|_, d| d.goal != key);
        self.results.retain(|_, r| r.goal != goal);
        Ok(())
    }

    fn apply_project(&mut self, key: &str, prop: &str, value: &J, id: &str) -> Result<(), String> {
        if !key_ok(key) { return Err(format!("{id}: a project key is letters, digits, _ . - (no colon)")) }
        if prop == "create" {
            if self.projects.contains_key(key) { return Err(format!("{id}: the project exists; write name/text")) }
            let c: ProjectCreate = serde_json::from_value(value.clone()).map_err(|e| format!("{id}.create: {e}"))?;
            self.projects.insert(key.to_string(), Project {
                key: key.to_string(),
                name: c.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| key.to_string()),
                text: c.text.unwrap_or_default(),
                status: "open".into(),
                at: now(),
            });
            return Ok(());
        }
        if !self.projects.contains_key(key) { self.ensure_project(key, None)?; }
        let p = self.projects.get(key).cloned().ok_or_else(|| format!("{id}: no such project"))?;
        let mut p = p;
        match prop {
            "name" => { let n = value.as_str().ok_or_else(|| format!("{id}.name: text is required"))?.trim().to_string(); if n.is_empty() { return Err(format!("{id}.name: text is required")) } p.name = n; }
            "text" => { let t = value.as_str().ok_or_else(|| format!("{id}.text: text is required"))?.trim().to_string(); p.text = t; }
            "status" => { let st = value.as_str().ok_or_else(|| format!("{id}.status: text is required"))?.trim().to_string(); if st.is_empty() { return Err(format!("{id}.status: text is required")) } p.status = st; }
            _ => return Err(format!("{id}.{prop} is the module's state; writable: create, name, text, status")),
        }
        self.projects.insert(key.into(), p);
        Ok(())
    }

    fn apply_goal(&mut self, key: &str, prop: &str, value: &J, id: &str) -> Result<(), String> {
        if !key_ok(key) { return Err(format!("{id}: a goal key is letters, digits, _ . - (no colon)")) }
        let normalized;
        let value = if prop == "plan" || prop == "create" { normalized = normalize_plan(value, prop == "create"); &normalized } else { value };
        if prop != "create" && !self.goals.contains_key(key) {
            // the door's entity_create arrives as the property writes of the new entity: the first Goal write makes it.
            let text = if prop == "text" { value.as_str().unwrap_or("").trim().to_string() } else { String::new() };
            let _ = self.ensure_project("main", None);
            self.goals.insert(key.into(), Goal { project: default_project(), text, status: "open".into(), at: now(), ..Default::default() });
        }
        if prop == "create" {
            if self.goals.contains_key(key) { return Err(format!("{id}: the goal exists; write plan/text/park/close or use another key")) }
            let c: Create = serde_json::from_value(value.clone()).map_err(|e| format!("{id}.create: {e}"))?;
            let text = c.text.trim().to_string();
            if text.is_empty() { return Err(format!("{id}.create: text is required")) }
            let project = c.project.as_deref().map(str::trim).filter(|p| !p.is_empty()).unwrap_or("main").to_string();
            self.ensure_project(&project, None)?;
            let plan = match c.plan { Some(p) => { validate_plan(&p, &self, key)?; Some(p) } None => Some(default_plan()) };
            let g = Goal { project, text, status: "open".into(), parked: false, max_plans: c.max_plans, plan_calls: 0, at: now(), ..Default::default() };
            self.goals.insert(key.to_string(), g);
            if let Some(p) = &plan {
                self.apply_plan(key, p)?;
                if let Some(cur) = self.goals.get_mut(key) {
                    cur.plan = Some(serde_json::to_value(p).unwrap_or(J::Null));
                    cur.plan_calls = 1;
                    cur.plan_result = Some(json!({"ok": true}));
                }
            }
            return Ok(());
        }
        let g = self.goals.get(key).cloned().ok_or_else(|| format!("{id}: no such goal (write create first)"))?;
        match prop {
            "text" => { let t = value.as_str().ok_or_else(|| format!("{id}.text: text is required"))?.trim().to_string(); if t.is_empty() { return Err(format!("{id}.text: text is required")) } let mut g = g; g.text = t; self.goals.insert(key.into(), g); }
            "project" => { let p = value.as_str().ok_or_else(|| format!("{id}.project: text is required"))?.trim().to_string(); if p.is_empty() { return Err(format!("{id}.project: text is required")) } self.ensure_project(&p, None)?; let mut g = g; g.project = p; self.goals.insert(key.into(), g); }
            "max_plans" => { let n = value.as_u64().ok_or_else(|| format!("{id}.max_plans: a whole number is required"))?; let mut g = g; g.max_plans = Some(n as u32); self.goals.insert(key.into(), g); }
            "park" | "parked" | "close" if key == DEFAULT_GOAL && value.as_bool() == Some(true) => return Err(format!("{id}: the permanent goal is always open and never parked")),
            "park" | "parked" => { let b = value.as_bool().ok_or_else(|| format!("{id}.{prop}: true or false"))?; let mut g = g; g.parked = b; self.goals.insert(key.into(), g); }
            "close" => { let b = value.as_bool().ok_or_else(|| format!("{id}.{prop}: true or false"))?; let mut g = g; g.status = if b { "closed".into() } else { "open".into() }; self.goals.insert(key.into(), g); }
            "plan" => {
                let p: Plan = serde_json::from_value(value.clone()).map_err(|e| format!("{id}.plan: {e}"))?;
                validate_plan(&p, &self, key)?;
                self.apply_plan(key, &p)?;
                let mut g = self.goals.get(key).cloned().unwrap_or(g);
                g.plan = Some(serde_json::to_value(&p).unwrap_or(J::Null)); g.plan_result = Some(json!({"ok": true})); g.planned_replan = g.replan.clone(); self.goals.insert(key.into(), g);
            }
            "report_handled_ts" => { let t = value.as_f64().ok_or_else(|| format!("{id}.report_handled_ts: a number is required"))?; let mut g = g; g.report_handled_ts = Some(t); self.goals.insert(key.into(), g); }
            _ => return Err(format!("{id}.{prop} is the module's state; writable: create, text, project, plan, max_plans, park, close, report_handled_ts")),
        }
        Ok(())
    }

    fn apply_task(&mut self, key: &str, prop: &str, value: &J, id: &str) -> Result<(), String> {
        let (g, k) = key.split_once(':').ok_or_else(|| format!("{id}: a task id is <goal>:<key>"))?;
        let eid = task_eid(g, k);
        let t = self.tasks.get(&eid).cloned().ok_or_else(|| format!("{id}: no such task"))?;
        if t.goal != g { return Err(format!("{id}: no such task")) }
        match prop {
            "redo" if value.as_bool() == Some(true) => { let mut t = t; t.status = if t.deps.is_empty() { "owed".into() } else { "open".into() }; t.finish = None; self.tasks.insert(eid, t); }
            "drop" if value.as_bool() == Some(true) => { let mut t = t; t.status = "dropped".into(); self.tasks.insert(eid, t); }
            _ => return Err(format!("{id}.{prop} is the module's state; writable: redo/drop (true)")),
        }
        Ok(())
    }

    fn apply_decision(&mut self, key: &str, prop: &str, value: &J, id: &str) -> Result<(), String> {
        let (g, k) = key.split_once(':').ok_or_else(|| format!("{id}: a decision id is <goal>:<key>"))?;
        let eid = card_eid(g, k);
        let d = self.decisions.get(&eid).cloned().ok_or_else(|| format!("{id}: no such decision"))?;
        if d.goal != g { return Err(format!("{id}: no such decision")) }
        match prop {
            "answer" | "decide" | "record" => {
                let (choice, rationale, by) = parse_decision_answer(value)?;
                self.answer_decision(&eid, &choice, rationale.as_deref(), by.as_deref(), if prop == "record" { Some(true) } else { None })?;
            }
            "escalate" => {
                let (why, by) = parse_escalation(value);
                let mut d = d;
                d.decider = "memo".into();
                d.status = "escalated".into();
                d.escalated_ts = Some(now());
                d.escalate = Some(why);
                if let Some(b) = by { d.rationale = Some(format!("escalated by {b}")); }
                let goal = d.goal.clone();
                self.decisions.insert(eid.clone(), d);
                self.recompute(&goal);
            }
            "drop" if value.as_bool() == Some(true) => {
                let mut d = d; d.status = "dropped".into(); let goal = d.goal.clone(); self.decisions.insert(eid.clone(), d);
                self.recompute(&goal);
                if let Some(g) = self.goals.get_mut(&goal) { g.replan = Some(format!("decision {eid} dropped")); }
            }
            "remember" => {
                let b = value.as_bool().ok_or_else(|| format!("{id}.remember: true or false"))?;
                let mut d = d; d.remember = b; self.decisions.insert(eid, d);
            }
            _ => return Err(format!("{id}.{prop} is the module's state; writable: answer, decide, record, escalate, drop, remember")),
        }
        Ok(())
    }

    fn answer_decision(&mut self, eid: &str, choice: &str, rationale: Option<&str>, by: Option<&str>, remember: Option<bool>) -> Result<(), String> {
        let d = self.decisions.get(eid).cloned().ok_or_else(|| format!("{eid}: no such decision"))?;
        if matches!(d.status.as_str(), "decided" | "skipped" | "dropped") {
            return Err(format!("{eid}: this decision is already {}", d.status));
        }
        let choice = choice.trim();
        if choice.is_empty() { return Err(format!("{eid}: a decision choice is required")) }
        if !d.options.is_empty() && !d.options.iter().any(|o| o == choice) {
            return Err(format!("{eid}: `{choice}` is not one of the options: {}", d.options.join(", ")));
        }
        let mut d = d;
        d.status = "decided".into();
        d.choice = Some(choice.to_string());
        d.summary = choice.to_string();
        if let Some(r) = rationale { if !r.trim().is_empty() { d.rationale = Some(head(r.trim(), 600)); } }
        d.decided_by = Some(by.unwrap_or(&d.decider).to_string());
        d.decided_ts = Some(now());
        if remember == Some(true) { d.remember = true; }
        let goal = d.goal.clone();
        self.decisions.insert(eid.into(), d);
        self.recompute(&goal);
        if let Some(g) = self.goals.get_mut(&goal) { g.replan = Some(format!("decision {eid} decided {choice}")); }
        Ok(())
    }

    /// The planner's answers to planner-decided decisions: an array of `{key, choice, rationale}` or an object
    /// `{key: choice}`. Only planner decisions are accepted here; memo/user decisions go through escalation/ask.
    pub fn apply_planner_decisions(&mut self, goal: &str, value: &J) -> Result<(), String> {
        let items: Vec<(String, String, Option<String>)> = match value {
            J::Array(a) => {
                let mut out = Vec::new();
                for item in a {
                    let key = item.get("key").and_then(J::as_str).ok_or_else(|| "planner decision answer needs a key".to_string())?;
                    let choice = item.get("choice").or_else(|| item.get("answer")).or_else(|| item.get("value")).and_then(J::as_str)
                        .ok_or_else(|| format!("planner decision {key} needs a choice"))?;
                    let rationale = item.get("rationale").or_else(|| item.get("why")).and_then(J::as_str).map(str::to_string);
                    out.push((key.to_string(), choice.to_string(), rationale));
                }
                out
            }
            J::Object(o) => o.iter().map(|(k, v)| {
                let (choice, rationale) = if let Some(s) = v.as_str() { (s.to_string(), None) }
                    else { (v.get("choice").or_else(|| v.get("answer")).and_then(J::as_str).unwrap_or("").to_string(), v.get("rationale").and_then(J::as_str).map(str::to_string)) };
                (k.clone(), choice, rationale)
            }).collect(),
            _ => return Err("planner decisions: an array or object is required".into()),
        };
        let mut planned: Vec<(String, String, Option<String>)> = Vec::new();
        for (key, choice, rationale) in items {
            let eid = decision_eid(goal, &key);
            let d = self.decisions.get(&eid).ok_or_else(|| format!("decision {eid}: no such decision"))?;
            if d.decider != "planner" { return Err(format!("decision {eid}: only the planner decides this one (decider {})", d.decider)) }
            if matches!(d.status.as_str(), "decided" | "skipped" | "dropped") { return Err(format!("decision {eid}: already {}", d.status)) }
            if !d.options.is_empty() && !d.options.iter().any(|o| o == &choice) { return Err(format!("decision {eid}: `{choice}` is not one of the options: {}", d.options.join(", "))) }
            planned.push((eid, choice, rationale));
        }
        for (eid, choice, rationale) in planned {
            self.answer_decision(&eid, &choice, rationale.as_deref(), Some("planner"), None)?;
        }
        self.save()
    }

    /// The planner escalates existing decisions to Memo: `[{key, why}]` or `{key: why}`.
    pub fn apply_planner_escalations(&mut self, goal: &str, value: &J) -> Result<(), String> {
        let items: Vec<(String, String)> = match value {
            J::Array(a) => a.iter().map(|item| {
                let key = item.get("key").and_then(J::as_str).unwrap_or("").to_string();
                let why = item.get("why").or_else(|| item.get("reason")).and_then(J::as_str).unwrap_or("the planner escalated it to Memo").to_string();
                (key, why)
            }).collect(),
            J::Object(o) => o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("the planner escalated it to Memo").to_string())).collect(),
            _ => return Err("planner escalations: an array or object is required".into()),
        };
        for (key, why) in items {
            if key.is_empty() { continue }
            let eid = decision_eid(goal, &key);
            let d = self.decisions.get(&eid).cloned().ok_or_else(|| format!("decision {eid}: no such decision"))?;
            if matches!(d.status.as_str(), "decided" | "skipped" | "dropped") { return Err(format!("decision {eid}: already {}", d.status)) }
            let mut d = d;
            d.decider = "memo".into();
            d.status = "escalated".into();
            d.escalated_ts = Some(now());
            d.escalate = Some(head(why.trim(), 600));
            self.decisions.insert(eid, d);
        }
        self.recompute(goal);
        self.save()
    }

    fn decision_choice(&self, goal: &str, when: &When) -> Option<bool> {
        let eid = if when.decision.contains(':') { when.decision.clone() } else { card_eid(goal, &when.decision) };
        let d = self.decisions.get(&eid)?;
        match d.status.as_str() {
            "decided" => Some(d.choice.as_deref() == Some(when.equals.as_str())),
            "skipped" | "dropped" => Some(false),
            _ => None,
        }
    }

    fn decision_ready(&self, d: &Decision, finished: &HashSet<String>) -> bool {
        !d.deps.iter().any(|x| !finished.contains(x))
    }

    /// Apply a validated plan. New keys create nodes; a listed task keeps its state unless it is stuck/failed (or
    /// done with redo), which runs again; drop frees tasks; edges append to the goal's existing edges; readiness is
    /// recomputed (goalgraph's `apply-plan`).
    fn apply_plan(&mut self, goal: &str, p: &Plan) -> Result<(), String> {
        for k in &p.drop {
            let e = if k.contains(':') { k.clone() } else { task_eid_key(goal, k) };
            if let Some(t) = self.tasks.get_mut(&e) { t.status = "dropped".into(); }
        }
        let mut kinds: HashMap<String, String> = HashMap::new();
        for t in &p.tasks { kinds.insert(t.key.clone(), task_eid(goal, &t.key)); }
        for w in &p.waits { kinds.insert(w.key.clone(), wait_eid(goal, &w.key)); }
        for c in &p.cards { kinds.insert(c.key.clone(), card_eid(goal, &c.key)); }
        for c in &p.decisions { kinds.insert(c.key.clone(), card_eid(goal, &c.key)); }
        for (e, t) in self.tasks.iter().filter(|(_, t)| t.goal == goal) { kinds.entry(t.key.clone()).or_insert_with(|| e.clone()); }
        for (e, w) in self.waits.iter().filter(|(_, w)| w.goal == goal) { kinds.entry(w.key.clone()).or_insert_with(|| e.clone()); }
        for (e, d) in self.decisions.iter().filter(|(_, d)| d.goal == goal) { kinds.entry(d.key.clone()).or_insert_with(|| e.clone()); }
        let node = |k: &str| -> String {
            if k.contains(':') { k.to_string() } else { kinds.get(k).cloned().unwrap_or_else(|| task_eid(goal, k)) }
        };
        let mut edges: Vec<(String, String)> = Vec::new();
        for t in &p.tasks {
            let e = task_eid(goal, &t.key);
            for a in &t.after { edges.push((node(a), e.clone())); }
            for b in &t.blocks { edges.push((e.clone(), node(b))); }
            if let Some(w) = &t.when { edges.push((node(&w.decision), e.clone())); }
        }
        for w in &p.waits {
            let e = wait_eid(goal, &w.key);
            for a in &w.after { edges.push((node(a), e.clone())); }
            for b in &w.blocks { edges.push((e.clone(), node(b))); }
        }
        let specs: Vec<(&DecisionSpec, &str)> = p.cards.iter().map(|c| (c, "user")).chain(p.decisions.iter().map(|d| (d, "planner"))).collect();
        for (c, _) in &specs {
            let e = card_eid(goal, &c.key);
            for a in &c.after { edges.push((node(a), e.clone())); }
            for b in &c.blocks { edges.push((e.clone(), node(b))); }
            if let Some(w) = &c.when { edges.push((node(&w.decision), e.clone())); }
        }
        for t in &p.tasks {
            let e = task_eid(goal, &t.key);
            let when = t.when.as_ref().map(|w| When { decision: node(&w.decision), equals: w.equals.clone() });
            if let Some(t0) = self.tasks.get(&e) {
                if t0.status == "stuck" || t0.status == "failed" || (t0.status == "done" && t.redo) {
                    if let Some(t1) = self.tasks.get_mut(&e) { t1.status = "open".into(); t1.redo = t.redo; if when.is_some() { t1.when = when.clone(); } }
                } else if let Some(t1) = self.tasks.get_mut(&e) { if when.is_some() { t1.when = when.clone(); } }
                continue;
            }
            let title = t.title.clone().or_else(|| t.text.clone()).unwrap_or_else(|| t.key.clone());
            let text = t.detail.clone().or_else(|| t.text.clone()).unwrap_or_default();
            self.tasks.insert(e.clone(), Task { goal: goal.into(), key: t.key.clone(), when, title, text, status: "open".into(), parent: t.parent.as_deref().map(|p| node(p)), redo: t.redo, ..Default::default() });
        }
        for w in &p.waits {
            let e = wait_eid(goal, &w.key);
            if self.waits.contains_key(&e) { continue; }
            self.waits.insert(e, Wait { goal: goal.into(), key: w.key.clone(), title: w.title.clone().unwrap_or_else(|| w.key.clone()), status: "open".into(), condition: w.condition.clone(), every_s: w.every_s, deadline_min: w.deadline_min, ..Default::default() });
        }
        for (c, def_decider) in &specs {
            let e = card_eid(goal, &c.key);
            let decider = c.decider.clone().unwrap_or_else(|| (*def_decider).to_string());
            let name = c.name.clone().unwrap_or_else(|| c.key.clone());
            let question = c.question.clone().or_else(|| c.summary.clone()).unwrap_or_else(|| name.clone());
            let when = c.when.as_ref().map(|w| When { decision: node(&w.decision), equals: w.equals.clone() });
            if let Some(d0) = self.decisions.get(&e).cloned() {
                if matches!(d0.status.as_str(), "open" | "escalated" | "waiting_user") {
                    let mut d = d0.clone();
                    if c.name.is_some() { d.name = name; }
                    if c.question.is_some() || c.summary.is_some() { d.question = question; }
                    if !c.options.is_empty() { d.options = c.options.clone(); }
                    if c.decider.is_some() { d.decider = decider; }
                    d.remember = d.remember || c.remember;
                    if when.is_some() { d.when = when; }
                    if let Some(r) = &c.rationale { d.rationale = Some(r.clone()); }
                    self.decisions.insert(e, d);
                }
                continue;
            }
            self.decisions.insert(e, Decision {
                goal: goal.into(), key: c.key.clone(), name, question, summary: c.summary.clone().unwrap_or_default(),
                status: "open".into(), options: c.options.clone(), decider, remember: c.remember, rationale: c.rationale.clone(), when, ..Default::default()
            });
        }
        for (src, tgt) in edges {
            if let Some(t) = self.tasks.get_mut(&src) { if !t.blocks.contains(&tgt) { t.blocks.push(tgt.clone()); } t.blocks.sort(); t.blocks.dedup(); }
            else if let Some(w) = self.waits.get_mut(&src) { if !w.blocks.contains(&tgt) { w.blocks.push(tgt.clone()); } w.blocks.sort(); w.blocks.dedup(); }
            else if let Some(d) = self.decisions.get_mut(&src) { if !d.blocks.contains(&tgt) { d.blocks.push(tgt.clone()); } d.blocks.sort(); d.blocks.dedup(); }
        }
        for t in &p.tasks {
            let Some(parent) = &t.parent else { continue };
            if let Some(p) = self.tasks.get_mut(&node(parent)) {
                if matches!(p.status.as_str(), "open" | "owed") { p.status = "split".into(); }
            }
        }
        self.rebuild_deps(goal);
        self.recompute(goal);
        self.announce_planner_decisions(goal);
        Ok(())
    }

    fn announce_planner_decisions(&mut self, goal: &str) {
        if self.goals.get(goal).map_or(true, |g| g.status != "open" || g.parked) { return }
        let finished: HashSet<String> = self.tasks.iter().filter(|(_, t)| t.goal == goal && matches!(t.status.as_str(), "done" | "dropped" | "skipped")).map(|(e, _)| e.clone())
            .chain(self.waits.iter().filter(|(_, w)| w.goal == goal && matches!(w.status.as_str(), "done" | "dropped")).map(|(e, _)| e.clone()))
            .chain(self.decisions.iter().filter(|(_, d)| d.goal == goal && matches!(d.status.as_str(), "decided" | "skipped" | "dropped")).map(|(e, _)| e.clone())).collect();
        let ready = self.decisions.iter().find(|(_, d)| d.goal == goal && d.decider == "planner" && d.status == "open" && self.decision_ready(d, &finished)).map(|(e, _)| e.clone());
        if let Some(eid) = ready {
            let pending = self.goals.get(goal).map(|g| g.replan.is_some() && g.replan != g.planned_replan).unwrap_or(false);
            if !pending {
                if let Some(g) = self.goals.get_mut(goal) { g.replan = Some(format!("decision {eid} open")); }
            }
        }
    }

    /// Dependencies are derived from the whole goal's blocks (an earlier plan's edges stay).
    fn rebuild_deps(&mut self, goal: &str) {
        for t in self.tasks.values_mut().filter(|t| t.goal == goal) { t.deps.clear(); }
        for w in self.waits.values_mut().filter(|w| w.goal == goal) { w.deps.clear(); }
        for d in self.decisions.values_mut().filter(|d| d.goal == goal) { d.deps.clear(); }
        let edges: Vec<(String, String)> = self.tasks.values().filter(|t| t.goal == goal).flat_map(|t| t.blocks.iter().map(|b| (task_eid(goal, &t.key), b.clone()))
                .chain(t.when.iter().map(|w| (w.decision.clone(), task_eid(goal, &t.key)))))
            .chain(self.waits.values().filter(|w| w.goal == goal).flat_map(|w| w.blocks.iter().map(|b| (wait_eid(goal, &w.key), b.clone()))))
            .chain(self.decisions.values().filter(|d| d.goal == goal).flat_map(|d| d.blocks.iter().map(|b| (card_eid(goal, &d.key), b.clone()))
                .chain(d.when.iter().map(|w| (w.decision.clone(), card_eid(goal, &d.key)))))).collect();
        for (src, tgt) in edges {
            if let Some(t) = self.tasks.get_mut(&tgt) { t.deps.push(src.clone()); }
            else if let Some(w) = self.waits.get_mut(&tgt) { w.deps.push(src.clone()); }
            else if let Some(d) = self.decisions.get_mut(&tgt) { d.deps.push(src.clone()); }
        }
        for t in self.tasks.values_mut().filter(|t| t.goal == goal) { t.deps.sort(); t.deps.dedup(); }
        for w in self.waits.values_mut().filter(|w| w.goal == goal) { w.deps.sort(); w.deps.dedup(); }
        for d in self.decisions.values_mut().filter(|d| d.goal == goal) { d.deps.sort(); d.deps.dedup(); }
    }

    /// A task with no unfinished dependency and status open is owed; a wait with none is armed; a decision with
    /// none is open for the planner, escalated to Memo, or waiting for the user. A skipped branch is finished.
    fn recompute(&mut self, goal: &str) {
        let skip_tasks: HashSet<String> = self.tasks.iter().filter(|(_, t)| t.goal == goal && matches!(t.status.as_str(), "open" | "owed")
            && t.when.as_ref().map(|w| self.decision_choice(goal, w) == Some(false)).unwrap_or(false)).map(|(e, _)| e.clone()).collect();
        let skip_decisions: HashSet<String> = self.decisions.iter().filter(|(_, d)| d.goal == goal && matches!(d.status.as_str(), "open" | "escalated" | "waiting_user")
            && d.when.as_ref().map(|w| self.decision_choice(goal, w) == Some(false)).unwrap_or(false)).map(|(e, _)| e.clone()).collect();
        for (e, t) in self.tasks.iter_mut() { if skip_tasks.contains(e) { t.status = "skipped".into(); } }
        for (e, d) in self.decisions.iter_mut() { if skip_decisions.contains(e) { d.status = "skipped".into(); } }
        let finished: HashSet<String> = self.tasks.iter().filter(|(_, t)| t.goal == goal && matches!(t.status.as_str(), "done" | "dropped" | "skipped")).map(|(e, _)| e.clone())
            .chain(self.waits.iter().filter(|(_, w)| w.goal == goal && matches!(w.status.as_str(), "done" | "dropped")).map(|(e, _)| e.clone()))
            .chain(self.decisions.iter().filter(|(_, d)| d.goal == goal && matches!(d.status.as_str(), "decided" | "skipped" | "dropped")).map(|(e, _)| e.clone())).collect();
        for t in self.tasks.values_mut().filter(|t| t.goal == goal) {
            if t.status != "open" { continue }
            if !t.deps.iter().any(|d| !finished.contains(d)) { t.status = "owed".into(); }
        }
        for d in self.decisions.values_mut().filter(|d| d.goal == goal) {
            if matches!(d.status.as_str(), "decided" | "skipped" | "dropped") { continue }
            if d.deps.iter().any(|x| !finished.contains(x)) { d.status = "open".into(); continue }
            if d.decider == "memo" {
                if d.status != "escalated" { d.escalated_ts = Some(now()); }
                d.status = "escalated".into();
            } else if d.decider == "user" {
                d.status = "waiting_user".into();
            } else {
                d.status = "open".into();
            }
        }
        for w in self.waits.values_mut().filter(|w| w.goal == goal) {
            if w.status != "open" { continue }
            if !w.deps.iter().any(|d| !finished.contains(d)) {
                w.status = "armed".into();
                if w.armed_ts.is_none() { w.armed_ts = Some(now()); }
            }
        }
    }

    /// The default goal is a regular open goal: it is never auto-parked under another goal, and its tasks are taken
    /// by the worker pool like any others. When its fixed memory/system pass ends, it starts the next pass; when no
    /// other goal is open it also solicits the next goal in chat. Returns whether the goal map changed.
    pub fn sync_default(&mut self, now: f64) -> Result<bool, String> {
        let other = self.goals.iter().any(|(k, g)| k != DEFAULT_GOAL && g.status == "open" && !g.parked);
        if self.goals.contains_key(DEFAULT_GOAL) {
            let mut changed = false;
            if let Some(g) = self.goals.get_mut(DEFAULT_GOAL) {
                if g.parked { g.parked = false; g.tell = if other { None } else { Some(format!("{} What should I work on?", DEFAULT_TEXT)) }; changed = true; }
                if g.status != "open" {
                    g.status = "open".into(); g.at = now; g.max_plans = None; g.plan_calls = 1;
                    g.plan = None; g.plan_result = None; g.plan_prompt = None; g.plan_msg = None;
                    g.plan_asked_ts = None; g.plan_called = None; g.idled = None; g.replan = None; g.planned_replan = None;
                    g.claim = None; g.report = None; g.reported_ts = None; g.reported_graph = None; g.report_handled_ts = None;
                    g.tell = if other { None } else { Some(format!("{} What should I work on?", DEFAULT_TEXT)) };
                    self.tasks.retain(|_, t| t.goal != DEFAULT_GOAL);
                    self.waits.retain(|_, w| w.goal != DEFAULT_GOAL);
                    self.decisions.retain(|_, d| d.goal != DEFAULT_GOAL);
                    self.results.retain(|_, r| r.goal != goal_eid(DEFAULT_GOAL));
                    let plan = default_self_plan();
                    g.plan = Some(serde_json::to_value(&plan).unwrap_or(J::Null));
                    g.plan_result = Some(json!({"ok": true}));
                    self.apply_plan(DEFAULT_GOAL, &plan)?;
                    return Ok(true);
                }
                if g.max_plans.is_some() { g.max_plans = None; changed = true; }
            }
            let has_default = self.tasks.values().any(|t| t.goal == DEFAULT_GOAL);
            let active = self.tasks.values().any(|t| t.goal == DEFAULT_GOAL && matches!(t.status.as_str(), "owed" | "running"));
            let plan_missing = self.goals.get(DEFAULT_GOAL).map(|g| g.plan.is_none()).unwrap_or(true);
            if has_default && !plan_missing {
                // a pass that is not running takes the plan's current text (a stuck one is tried again with it); a running one is left alone
                let mut refreshed = false;
                for spec in default_self_plan().tasks {
                    let want = spec.detail.clone().or(spec.text.clone()).unwrap_or_default();
                    if let Some(t) = self.tasks.get_mut(&task_eid(DEFAULT_GOAL, &spec.key)) {
                        if t.status != "running" && t.text != want {
                            t.text = want;
                            if t.status == "stuck" { t.status = "owed".into(); t.receipt = None; t.continues = 0; t.retries = 0; t.carry = None; }
                            refreshed = true;
                        }
                    }
                }
                if refreshed { return Ok(true); }
            }
            if has_default && active && !plan_missing {
                let missing: Vec<TaskSpec> = default_self_plan().tasks.into_iter().filter(|t| !self.tasks.contains_key(&task_eid(DEFAULT_GOAL, &t.key))).collect();
                if !missing.is_empty() {
                    self.apply_plan(DEFAULT_GOAL, &Plan { tasks: missing, waits: vec![], cards: vec![], decisions: vec![], drop: vec![] })?;
                    return Ok(true);
                }
            }
            if !has_default || plan_missing || !active {
                self.tasks.retain(|_, t| t.goal != DEFAULT_GOAL);
                self.waits.retain(|_, w| w.goal != DEFAULT_GOAL);
                self.decisions.retain(|_, d| d.goal != DEFAULT_GOAL);
                self.results.retain(|_, r| r.goal != goal_eid(DEFAULT_GOAL));
                let plan = default_self_plan();
                if let Some(g) = self.goals.get_mut(DEFAULT_GOAL) {
                    g.plan = Some(serde_json::to_value(&plan).unwrap_or(J::Null));
                    g.plan_result = Some(json!({"ok": true}));
                    g.plan_calls = 1;
                    g.replan = None;
                    g.idled = None;
                }
                self.apply_plan(DEFAULT_GOAL, &plan)?;
                return Ok(true);
            }
            return Ok(changed);
        }
        let plan = default_self_plan();
        self.ensure_project("main", None)?;
        let g = Goal {
            project: default_project(), text: DEFAULT_TEXT.into(), status: "open".into(), parked: false, max_plans: None, plan_calls: 1, at: now,
            plan: Some(serde_json::to_value(&plan).unwrap_or(J::Null)), plan_result: Some(json!({"ok": true})),
            tell: if other { None } else { Some(format!("{} What should I work on?", DEFAULT_TEXT)) }, ..Default::default()
        };
        self.goals.insert(DEFAULT_GOAL.into(), g);
        self.apply_plan(DEFAULT_GOAL, &plan)?;
        Ok(true)
    }
    /// One beat of goalgraph's reflex and planner: an idle goal asks for a plan, and a pending reason calls the planner
    /// once (goalgraph's `reflex-plan` / `call-planner`). The model turn runs outside; `planner_reply` lands its answer.
    pub fn tick(&mut self, now: f64) -> Result<(), String> {
        let default_changed = self.sync_default(now)?;
        let goals: Vec<String> = self.goals.keys().cloned().collect();
        let mut changed = false;
        for goal in goals {
            changed |= self.reflex(&goal, now);
            changed |= self.call_planner(&goal, now);
        }
        if changed || default_changed { self.save()?; }
        Ok(())
    }

    fn reflex(&mut self, goal: &str, now: f64) -> bool {
        if goal == DEFAULT_GOAL { return false }
        let Some(g) = self.goals.get(goal) else { return false };
        if g.status != "open" || g.parked || g.text.trim().is_empty() { return false }
        if self.plan_pending(goal) || self.moving(goal, now) || self.capped(goal) { return false }
        let reason = format!("idle {}", self.graph_sig(goal));
        if g.idled.as_deref() == Some(reason.as_str()) { return false }
        if let Some(g) = self.goals.get_mut(goal) { g.idled = Some(reason.clone()); g.replan = Some(reason); }
        true
    }

    fn call_planner(&mut self, goal: &str, now: f64) -> bool {
        if goal == DEFAULT_GOAL { return false }
        if let Some(g) = self.goals.get(goal) { if g.status != "open" || g.parked { return false } }
        if !self.plan_pending(goal) || self.capped(goal) { return false }
        let Some(g) = self.goals.get(goal) else { return false };
        if g.plan_called == g.replan { return false }
        let prompt = self.planner_text(goal);
        let replan = g.replan.clone();
        if let Some(g) = self.goals.get_mut(goal) {
            g.plan_called = replan;
            g.plan_calls += 1;
            g.plan_prompt = Some(prompt);
            g.plan_asked_ts = Some(now);
        }
        true
    }

    /// The prompt a planner pass would get now, or None when the goal is closed, not pending or capped.
    pub fn plan_due(&self, goal: &str) -> Option<String> {
        let g = self.goals.get(goal)?;
        if g.status != "open" || !self.plan_pending(goal) || self.capped(goal) { return None }
        Some(self.planner_text(goal))
    }

    fn plan_pending(&self, goal: &str) -> bool {
        self.goals.get(goal).map(|g| g.replan.is_some() && g.replan != g.planned_replan).unwrap_or(false)
    }

    fn capped(&self, goal: &str) -> bool {
        self.goals.get(goal).and_then(|g| g.max_plans.map(|m| g.plan_calls >= m)).unwrap_or(false)
    }

    /// The planner lane's answer: the last FULFILLED line is the claim, and the pass answers the reason it was called
    /// for, even when it wrote no plan, so the goal does not wait for ever (goalgraph's `planner-claim`).
    pub fn planner_reply(&mut self, goal: &str, text: &str) -> Result<(), String> {
        let mut g = self.goals.get(goal).cloned().ok_or_else(|| format!("{goal}: no such goal"))?;
        g.plan_msg = None;
        if let Some(claim) = fulfilled(text) { g.claim = Some(head(&claim, 600)); }
        if text.contains("planner call failed") || text.contains("plan was refused") {
            g.tell = Some(format!("goal {}: the planner did not plan: {}", goal_eid(goal), head(text, 300)));
        }
        g.planned_replan = g.plan_called.clone().or(g.planned_replan);
        self.goals.insert(goal.into(), g);
        self.save()
    }

    fn planner_text(&self, goal: &str) -> String {
        let g = match self.goals.get(goal) { Some(g) => g, None => return String::new() };
        let refused = match &g.plan_result {
            Some(v) if v.get("ok") == Some(&J::Bool(false)) => format!("Your last plan was refused: {} Nothing it said was applied.\n\n", text_of(v.get("error").unwrap_or(&J::Null))),
            _ => String::new(),
        };
        let p1 = "Reply with ONE JSON object only: {\"plan\": {\"tasks\": [{\"key\", \"text\": \"what to do and its receipt\", \"after\": [keys], \"parent\": \"<split task key>\", \"when\": {\"decision\", \"equals\"}}], \"decisions\": [{\"key\", \"question\", \"options\": [], \"decider\": \"planner|memo|user\", \"remember\": false, \"after\": [], \"blocks\": [], \"when\": null}], \"cards\": [], \"waits\": [], \"drop\": []}, \"decisions\": [{\"key\", \"choice\", \"rationale\"}], \"escalate\": [{\"key\", \"why\"}], \"verdict\": \"PLANNED <what changed>\"}. Omit null fields. A card only for a real user decision; a wait only for time outside a turn.";
        let p2 = "A task is one worker turn: one task per job, not per step. A split task was too big: add sub-tasks with parent = its key. Listing a stuck or failed key runs it again; a done one with redo: true; drop frees it. Keep existing keys; running and done tasks keep their state. A wait is {key, title, condition: {field, prop, equals}, every_s (min 10), deadline_min, after?, blocks?}. Decisions form a tree: when {decision, equals} picks a branch, the other branch is skipped. Answer planner decisions in \"decisions\"; a memo decision goes to Memo, a user decision to the person. remember: true keeps the value for the project. A worker ending ESCALATE <question> comes back to you.";
        let p3 = "All tasks done and the receipts prove the goal: {\"verdict\": \"FULFILLED <receipt>\"}, no plan. Nothing new needed: {\"verdict\": \"UNCHANGED <why>\"}. You never close a goal.";
        let p4 = "The verdict is one line: PLANNED / FULFILLED / UNCHANGED.";
        let project = self.goals.get(goal).map(|g| g.project.clone()).unwrap_or_default();
        let recorded = self.recorded_decisions_lines(goal);
        let recorded_block = if recorded.is_empty() { String::new() } else { format!("\n\nRecorded decisions for project {project}:\n{}", recorded.join("\n")) };
        format!("PLANNER for goal {} (project {}): {}\nCalled because: {}\n\nGraph:\n{}{}\n\n{}{}\n{}\n{}\n{}",
            goal_eid(goal), project, g.text, head(g.replan.as_deref().unwrap_or("no reason given"), 400),
            self.graph_lines(goal), recorded_block, refused, p1, p2, p3, p4)
    }

    fn recorded_decisions_lines(&self, goal: &str) -> Vec<String> {
        let Some(g) = self.goals.get(goal) else { return vec![] };
        self.decisions.iter().filter(|(_, d)| d.remember && d.status == "decided"
            && self.goals.get(&d.goal).map(|x| x.project == g.project).unwrap_or(false))
            .map(|(e, d)| format!("- {e}: {} -> {} ({}{})", d.question, d.choice.clone().unwrap_or_default(), d.decided_by.clone().unwrap_or_else(|| "unknown".into()), d.rationale.as_ref().map(|r| format!("; {r}")).unwrap_or_default()))
            .collect()
    }

    /// Start a planner turn: a goal with a pending reason and no turn in flight. The caller runs the model and returns
    /// the answer through `planner_reply`.
    pub fn begin_plan(&mut self, now: f64) -> Result<Option<(String, String)>, String> {
        let goal = self.goals.iter().find(|(k, g)| g.status == "open" && !g.parked && g.plan_prompt.is_some() && g.plan_msg.is_none() && self.plan_pending(k) && !self.capped(k)).map(|(k, _)| k.clone());
        let Some(goal) = goal else { return Ok(None) };
        let prompt = self.goals[&goal].plan_prompt.clone().unwrap_or_default();
        if let Some(g) = self.goals.get_mut(&goal) { g.plan_msg = Some("inline".into()); g.plan_asked_ts = Some(now); }
        self.save()?;
        Ok(Some((goal, prompt)))
    }

    /// Keep a refused plan on the goal, so the next planner pass is told (goalgraph's `plan_result`).
    pub fn remember_plan_error(&mut self, goal: &str, error: &str) -> Result<(), String> {
        if let Some(g) = self.goals.get_mut(goal) {
            g.plan_result = Some(json!({"ok": false, "error": error}));
            g.tell = Some(format!("goal {}: the plan was refused: {error}", goal_eid(goal)));
        }
        self.save()
    }

    /// The worker lane's text for a running task: the task, its goal and what it waited on.
    pub fn worker_text(&self, eid: &str) -> Result<String, String> {
        let t = self.tasks.get(eid).ok_or_else(|| format!("{eid}: no such task"))?;
        let mut done = Vec::new();
        for d in &t.deps {
            if let Some(x) = self.tasks.get(d) { if matches!(x.status.as_str(), "done" | "dropped") { done.push(format!("{d}: {}", x.receipt.clone().unwrap_or_default())); } }
            else if let Some(w) = self.waits.get(d) { if w.status == "done" { done.push(format!("{d}: {}", w.receipt.clone().unwrap_or_default())); } }
            else if let Some(c) = self.decisions.get(d) { if c.status == "decided" { done.push(format!("{d}: {}{}", c.choice.clone().unwrap_or_else(|| c.summary.clone()), c.rationale.as_ref().map(|r| format!(" ({r})")).unwrap_or_default())); } }
        }
        let carry = t.carry.as_ref().map(|c| format!("\n\nYour last step said: {c}\nContinue.")).unwrap_or_default();
        Ok(format!("Task {eid} (goal {}): {}\n{}{}\nDone before it: {}\nEnd with DONE <receipt> / FAILED <why> / STUCK <need> / ESCALATE <a choice for the planner> / SPLIT <parts>.",
            goal_eid(&t.goal), t.title, t.text, carry, if done.is_empty() { "nothing".to_string() } else { done.join("; ") }))
    }

    /// The wait adapter reports what it saw: due at the wait's own pace, done when the condition holds, failed once the
    /// deadline passes (goalgraph's `check-wait`). The adapter reads the seat's field; the module owns the verdict.
    pub fn check_wait(&mut self, eid: &str, seen: &J, now: f64) -> Result<(), String> {
        let w = self.waits.get(eid).cloned().ok_or_else(|| format!("{eid}: no such wait"))?;
        if w.status != "armed" { return Ok(()) }
        if let Some(last) = w.last_check_ts { if now - last < w.every_s.max(10) as f64 { return Ok(()) } }
        let holds = w.condition.get("equals").map(|e| e == seen).unwrap_or(false);
        let field = w.condition.get("field").map(text_of).unwrap_or_default();
        let prop = w.condition.get("prop").map(text_of).unwrap_or_default();
        let shown = format!("{field}.{prop} = {}", text_of(seen));
        let mut w = w;
        w.last_check_ts = Some(now);
        w.last_check_result = Some(shown.clone());
        let goal = w.goal.clone();
        if holds {
            w.receipt = Some(shown);
            w.ended_ts = Some(now);
            w.status = "done".into();
        } else if now - w.armed_ts.unwrap_or(now) >= 60.0 * w.deadline_min as f64 {
            w.receipt = Some(format!("unmet after {} min: {shown}", w.deadline_min));
            w.ended_ts = Some(now);
            w.escalate = Some(format!("goal {}: the wait {} failed -- unmet after {} min: {shown}", goal_eid(&goal), w.title, w.deadline_min));
            w.status = "failed".into();
        }
        let failed = w.status == "failed";
        let escalation = w.escalate.clone();
        self.waits.insert(eid.into(), w);
        if failed {
            if let Some(g) = self.goals.get_mut(&goal) {
                g.replan = Some(format!("wait {eid} failed"));
                g.tell = escalation;
            }
        }
        self.recompute(&goal);
        self.save()
    }

    /// The report the chat turn should get, if the graph is quiet and this state was not reported yet (goalgraph's
    /// `report_due`). Recording it is `report`.
    pub fn report_due(&self, goal: &str, now: f64) -> Option<String> {
        if goal == DEFAULT_GOAL { return None; }
        let g = self.goals.get(goal)?;
        if g.status != "open" || g.parked { return None }
        let escalated = self.has_escalated_decision(goal);
        if !escalated && g.replan.is_some() && g.replan != g.planned_replan { return None }
        if !escalated && (self.moving(goal, now) || self.graph_nodes(goal) == 0) { return None }
        if g.reported_graph.as_deref() == Some(self.report_sig(goal).as_str()) { return None }
        Some(self.report_text(goal, now))
    }

    fn has_escalated_decision(&self, goal: &str) -> bool {
        self.decisions.values().any(|d| d.goal == goal && d.status == "escalated")
    }

    /// Record that the chat turn was told: fill `report` once per graph state (goalgraph's `tell-graph`).
    pub fn report(&mut self, goal: &str, now: f64) -> Result<Option<String>, String> {
        if goal == DEFAULT_GOAL { return Ok(None); }
        let Some(text) = self.report_due(goal, now) else { return Ok(None) };
        let sig = self.report_sig(goal);
        if let Some(g) = self.goals.get_mut(goal) {
            g.reported_graph = Some(sig);
            g.reported_ts = Some(now);
            g.report = Some(text.clone());
        }
        self.save()?;
        Ok(Some(text))
    }

    /// What the goal needs to tell the chat: a quiet graph's report (done / needs a decision) and any
    /// escalation a failed wait set. Each is returned once; `tell` is cleared after it is handed out.
    pub fn notices(&mut self, now: f64) -> Result<Vec<(String, String)>, String> {
        let goals: Vec<String> = self.goals.keys().cloned().collect();
        let mut out = Vec::new();
        let mut changed = false;
        for goal in goals {
            if let Some(text) = self.report(&goal, now)? { out.push((goal.clone(), text)); changed = true; }
            if let Some(g) = self.goals.get_mut(&goal) {
                if let Some(text) = g.tell.take() { out.push((goal.clone(), text)); changed = true; }
            }
        }
        if changed { self.save()?; }
        Ok(out)
    }

    /// User decisions that have not been asked yet: one message per decision, returned once. The bridge posts
    /// these to the main chat so the person can answer; machinery reports stay in GoalReports.
    pub fn ask_notices(&mut self, now: f64) -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::new();
        let mut changed = false;
        let ids: Vec<String> = self.decisions.iter().filter(|(_, d)| d.status == "waiting_user" && d.asked_ts.is_none()).map(|(e, _)| e.clone()).collect();
        for eid in ids {
            let Some(d) = self.decisions.get(&eid).cloned() else { continue };
            let opts = if d.options.is_empty() { String::new() } else { format!(" Options: {}.", d.options.join(", ")) };
            let text = format!("goal {} asks you: {} ({}).{} Answer on {} with .answer.", goal_eid(&d.goal), d.question, eid, opts, eid);
            if let Some(d) = self.decisions.get_mut(&eid) { d.asked_ts = Some(now); }
            out.push((d.goal.clone(), text));
            changed = true;
        }
        if changed { self.save()?; }
        Ok(out)
    }

    fn report_sig(&self, goal: &str) -> String {
        let replan = self.goals.get(goal).and_then(|g| g.replan.clone()).unwrap_or_default();
        format!("{}|{replan}", self.graph_sig(goal))
    }

    fn graph_sig(&self, goal: &str) -> String {
        let mut parts: Vec<String> = self.tasks.iter().filter(|(_, t)| t.goal == goal).map(|(e, t)| format!("{e}:{}", t.status))
            .chain(self.waits.iter().filter(|(_, w)| w.goal == goal).map(|(e, w)| format!("{e}:{}", w.status)))
            .chain(self.decisions.iter().filter(|(_, d)| d.goal == goal).map(|(e, d)| format!("{e}:{}", d.status))).collect();
        parts.sort();
        parts.join(",")
    }

    fn graph_nodes(&self, goal: &str) -> usize {
        self.tasks.values().filter(|t| t.goal == goal).count()
            + self.waits.values().filter(|w| w.goal == goal).count()
            + self.decisions.values().filter(|d| d.goal == goal).count()
    }

    fn stalled(&self, goal: &str, now: f64) -> Vec<String> {
        let mut v: Vec<String> = self.tasks.iter().filter(|(_, t)| t.goal == goal && t.status == "running" && now - t.started_ts.unwrap_or(now) > 900.0).map(|(e, _)| e.clone()).collect();
        v.sort();
        v
    }

    fn report_text(&self, goal: &str, now: f64) -> String {
        let Some(g) = self.goals.get(goal) else { return String::new() };
        let mut rows = vec![format!("goal {} has nothing moving (replan: {})", goal_eid(goal), g.replan.clone().unwrap_or_else(|| "None".into()))];
        rows.push(match &g.claim { Some(c) => format!("The planner says FULFILLED: {c}"), None => "The planner has not claimed the goal done.".into() });
        let stalled = self.stalled(goal, now);
        if !stalled.is_empty() { rows.push(format!("Stalled (running over 15 minutes): {}", stalled.join(", "))); }
        if let Some(m) = g.max_plans { if g.plan_calls >= m { rows.push(format!("The planner limit is reached (max_plans {m}): no more planner passes are made for this goal. Raise max_plans, or close the goal.")); } }
        if self.has_escalated_decision(goal) { rows.push("Escalated decisions are in the graph below: Memo answers each with Decision.answer (choice, rationale, by='memo').".into()); }
        rows.push("The goal graph now:".into());
        rows.push(self.graph_lines(goal));
        rows.push("Close the goal if the receipts prove it, or send it back with what is missing.".into());
        rows.join("\n")
    }

    fn graph_lines(&self, goal: &str) -> String {
        let mut rows: Vec<String> = Vec::new();
        for (e, t) in self.tasks.iter().filter(|(_, t)| t.goal == goal) {
            let waits = if t.deps.is_empty() { String::new() } else { format!(" (waits on {})", t.deps.join(", ")) };
            let receipt = t.receipt.as_ref().map(|r| format!(" -- receipt: {}", head(r, 160))).unwrap_or_default();
            rows.push(format!("- task {e} [{}] {}{}{}", t.status, t.title, waits, receipt));
        }
        for (e, w) in self.waits.iter().filter(|(_, w)| w.goal == goal) {
            let waits = if w.deps.is_empty() { String::new() } else { format!(" (waits on {})", w.deps.join(", ")) };
            let note = w.receipt.clone().or_else(|| w.last_check_result.clone()).map(|r| format!(" -- {}", head(&r, 160))).unwrap_or_default();
            rows.push(format!("- wait {e} [{}] {}{}{}", w.status, w.title, waits, note));
        }
        for (e, d) in self.decisions.iter().filter(|(_, d)| d.goal == goal) {
            let opts = if d.options.is_empty() { String::new() } else { format!(" options: {}", d.options.join(", ")) };
            let value = if let Some(c) = &d.choice {
                format!(" = {}{}", c, d.rationale.as_ref().map(|r| format!(" ({r})")).unwrap_or_default())
            } else if !d.summary.is_empty() && d.summary != d.question { format!(" = {}", d.summary) } else { String::new() };
            let when = d.when.as_ref().map(|w| format!(" when {}={}", w.decision, w.equals)).unwrap_or_default();
            rows.push(format!("- decision {e} [{}] {} (decider: {}{}){}{}{}", d.status, d.question, d.decider, opts, value, when, d.decided_by.as_ref().map(|b| format!(" by {b}")).unwrap_or_default()));
        }
        if rows.is_empty() { "(empty: nothing planned yet)".into() } else { rows.join("\n") }
    }

    /// The worker pool (goalgraph's `Pool.pump`): one owed task is taken when a slot is free. The caller runs the returned
    /// task's worker turn and writes its reply back into this state.
    pub fn pump(&mut self, size: u32) -> Result<Option<String>, String> {
        let busy = self.tasks.values().filter(|t| t.status == "running").count() as u32;
        if busy >= size { return Ok(None); }
        let next = self.tasks.iter().filter(|(_, t)| t.status == "owed" && self.goals.get(&t.goal).map_or(true, |g| g.status == "open" && !g.parked)).map(|(e, _)| e.clone()).next();
        match next {
            Some(e) => { self.take(&e)?; Ok(Some(e)) }
            None => Ok(None),
        }
    }

    /// A worker takes an owed task (goalgraph's `take`).
    pub fn take(&mut self, eid: &str) -> Result<(), String> {
        let t = self.tasks.get_mut(eid).ok_or_else(|| format!("{eid}: no such task"))?;
        if t.status != "owed" { return Err(format!("{eid}: only an owed task can be taken (it is {})", t.status)) }
        t.status = "running".into();
        t.runs += 1;
        t.started_ts = Some(now());
        self.save()
    }

    /// A task owed or running when the seat stopped goes back to the pool (goalgraph's `reowe`).
    pub fn reowe(&mut self, eid: &str) -> Result<(), String> {
        let t = self.tasks.get_mut(eid).ok_or_else(|| format!("{eid}: no such task"))?;
        if !matches!(t.status.as_str(), "owed" | "running") { return Err(format!("{eid}: only an owed or running task can be reowed (it is {})", t.status)) }
        t.status = "owed".into();
        self.save()
    }

    /// The worker lane's text for a running task: the last DONE/FAILED/STUCK/SPLIT line ends it; a reply with none of them
    /// continues the same task twice, then ends it stuck (goalgraph's `worker_reply`).
    pub fn worker_reply(&mut self, eid: &str, text: &str, session: Option<&str>) -> Result<(), String> {
        let t = self.tasks.get(eid).cloned().ok_or_else(|| format!("{eid}: no such task"))?;
        if t.status != "running" { return Err(format!("{eid}: only a running task takes a reply (it is {})", t.status)) }
        match parse_verdict(text) {
            Some((v, clean)) => self.finish(eid, &v, &clean, session),
            None if t.continues < 2 && !text.trim().is_empty() => {
                let mut t = t;
                t.continues += 1;
                t.carry = Some(head(text.trim(), 600));
                t.status = "owed".into();
                self.tasks.insert(eid.into(), t);
                self.save()
            }
            None => {
                let mut t = t;
                t.retries += 1;
                t.continues = 0;
                t.carry = None;
                t.status = "owed".into();
                self.tasks.insert(eid.into(), t);
                self.save()
            }
        }
    }

    /// A worker verdict ends a running task and leaves a Result entity for the run (goalgraph's `finish`).
    pub fn finish(&mut self, eid: &str, verdict: &str, detail: &str, session: Option<&str>) -> Result<(), String> {
        let t = self.tasks.get(eid).cloned().ok_or_else(|| format!("{eid}: no such task"))?;
        let (v, detail) = match verdict {
            "done" | "failed" | "stuck" | "split" => (verdict, detail.to_string()),
            "escalate" | "decide" => ("stuck", format!("decision escalated to planner: {detail}")),
            _ => ("stuck", detail.to_string()),
        };
        let detail = detail.as_str();
        let n = t.runs.max(1);
        let res = result_eid(&t.goal, &t.key, n);
        let receipt = head(detail, 600);
        let label = if t.title.is_empty() { eid.to_string() } else { t.title.clone() };
        let name = format!("{v} {label}");
        self.results.insert(res.clone(), TaskResult { name, task: eid.into(), goal: goal_eid(&t.goal), outcome: v.into(), receipt: receipt.clone(), session: session.map(str::to_string), ts: now() });
        let mut t = t;
        t.runs = n;
        t.continues = 0;
        t.retries = 0;
        t.result = Some(res);
        t.receipt = Some(receipt);
        t.ended_ts = Some(now());
        t.status = v.into();
        let goal = t.goal.clone();
        let has_children = self.tasks.values().any(|x| x.parent.as_deref() == Some(eid));
        self.tasks.insert(eid.into(), t);
        if matches!(v, "done" | "failed" | "stuck") || (v == "split" && !has_children) {
            if let Some(g) = self.goals.get_mut(&goal) {
                g.replan = Some(format!("task {eid} {v}"));
                if matches!(v, "failed" | "stuck") {
                    g.tell = Some(format!("goal {}: task {} {}: {}", goal_eid(&goal), eid, v, head(detail, 600)));
                }
            }
        }
        self.settle_splits(&goal);
        self.recompute(&goal);
        self.save()
    }

    /// A split task ends when every sub-task has ended done or dropped; it is done when one is done (goalgraph's
    /// `close-split`), and its own parent is settled next.
    fn settle_splits(&mut self, goal: &str) {
        loop {
            let mut changed = false;
            let split: Vec<String> = self.tasks.iter().filter(|(_, t)| t.goal == goal && t.status == "split").map(|(e, _)| e.clone()).collect();
            for eid in split {
                let kids: Vec<String> = self.tasks.values().filter(|t| t.parent.as_deref() == Some(eid.as_str())).map(|t| t.status.clone()).collect();
                if kids.is_empty() || !kids.iter().all(|s| matches!(s.as_str(), "done" | "dropped")) { continue }
                let any_done = kids.iter().any(|s| s == "done");
                if let Some(p) = self.tasks.get_mut(&eid) {
                    p.receipt = Some(if any_done { "its sub-tasks are done".into() } else { "all its sub-tasks were dropped".into() });
                    p.status = if any_done { "done" } else { "dropped" }.into();
                    p.ended_ts = Some(now());
                    changed = true;
                }
                if any_done {
                    if let Some(g) = self.goals.get_mut(goal) { g.replan = Some(format!("task {eid} done")); }
                }
            }
            if !changed { break }
        }
    }

    fn save(&self) -> Result<(), String> {
        let path = &self.path;
        if path.as_os_str().is_empty() { return Err("the goals state has no store path".into()); }
        if let Some(dir) = path.parent() { fs::create_dir_all(dir).map_err(|e| format!("{}: cannot make the folder: {e}", dir.display()))?; }
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        fs::write(&tmp, text).map_err(|e| format!("{}: cannot write: {e}", tmp.display()))?;
        fs::rename(&tmp, path).map_err(|e| { let _ = fs::remove_file(&tmp); format!("{}: cannot replace: {e}", path.display()) })
    }

    fn project_of_goal(&self, goal: &str) -> String {
        self.goals.get(goal).map(|g| g.project.clone()).unwrap_or_else(default_project)
    }

    /// The compact current view the reactor and Memo read from `membrane::GoalState:main.state`, grouped by Project.
    pub fn goal_state(&self) -> J {
        let open: HashSet<&String> = self.goals.iter().filter(|(_, g)| g.status == "open").map(|(k, _)| k).collect();
        let ids: Vec<String> = self.goals.keys().cloned().collect();
        let summary: Vec<String> = self.goals.iter().filter(|(k, _)| open.contains(k)).map(|(k, g)| format!("{} [{}] {}", k, g.status, head(&g.text, 80))).collect();
        let goals: Vec<J> = self.goals.iter().filter(|(k, _)| open.contains(k)).map(|(k, g)| json!({
            "id": k, "project": g.project, "text": head(&g.text, 600), "status": g.status, "parked": g.parked,
            "has_plan": g.plan.is_some(), "max_plans": g.max_plans,
            "plan_calls": g.plan_calls, "replan": g.replan.clone().map(|r| head(&r, 300)), "report": g.report.clone().map(|r| head(&r, 600))
        })).collect();
        let tasks: Vec<J> = self.tasks.iter().filter(|(_, t)| open.contains(&t.goal)).map(|(eid, t)| json!({
            "id": eid, "goal": t.goal, "project": self.project_of_goal(&t.goal), "key": t.key, "title": head(&t.title, 300),
            "status": t.status, "runs": t.runs, "started_ts": t.started_ts,
            "ended_ts": t.ended_ts, "receipt": t.receipt.as_ref().map(|r| head(r, 240)), "when": t.when
        })).collect();
        let decisions: Vec<J> = self.decisions.iter().filter(|(_, d)| open.contains(&d.goal)).map(|(eid, d)| json!({
            "id": eid, "goal": d.goal, "project": self.project_of_goal(&d.goal), "key": d.key,
            "name": d.name, "question": head(&d.question, 400), "status": d.status, "decider": d.decider,
            "options": d.options, "choice": d.choice, "rationale": d.rationale.as_ref().map(|r| head(r, 300)),
            "decided_by": d.decided_by, "remember": d.remember, "deps": d.deps, "blocks": d.blocks, "when": d.when
        })).collect();
        let active: Vec<String> = self.tasks.iter().filter(|(_, t)| matches!(t.status.as_str(), "running" | "owed"))
            .map(|(eid, _)| eid.clone()).collect();
        let projects: Vec<J> = self.projects.iter().map(|(k, p)| json!({
            "id": k, "name": p.name, "text": head(&p.text, 300), "status": p.status,
            "goals": self.goals.iter().filter(|(_, g)| &g.project == k).map(|(gk, _)| gk.clone()).collect::<Vec<_>>(),
            "tasks": self.tasks.iter().filter(|(_, t)| &self.project_of_goal(&t.goal) == k && open.contains(&t.goal)).map(|(e, _)| e.clone()).collect::<Vec<_>>(),
            "decisions": self.decisions.iter().filter(|(_, d)| &self.project_of_goal(&d.goal) == k && open.contains(&d.goal)).map(|(e, _)| e.clone()).collect::<Vec<_>>()
        })).collect();
        let directory = json!({
            "goals": self.goals.keys().cloned().collect::<Vec<_>>(),
            "tasks": self.tasks.keys().cloned().collect::<Vec<_>>(),
            "decisions": self.decisions.keys().cloned().collect::<Vec<_>>(),
            "projects": self.projects.keys().cloned().collect::<Vec<_>>(),
            "waits": self.waits.keys().cloned().collect::<Vec<_>>(),
            "results": self.results.keys().cloned().collect::<Vec<_>>()
        });
        let issues: Vec<J> = self.tasks.iter().filter(|(_, t)| open.contains(&t.goal)).filter_map(|(e, t)| issue_of(e, t))
            .chain(self.decisions.iter().filter(|(_, d)| open.contains(&d.goal)).filter_map(|(e, d)| decision_issue_of(e, d))).map(J::Object).collect();
        json!({"ids": ids, "summary": summary, "goals": goals, "tasks": tasks, "decisions": decisions, "active": active, "projects": projects, "directory": directory, "issues": issues})
    }

    /// The cells to publish: one entity per goal/task/wait/decision/project, with the properties the reactor, the page and Memo read.
    pub fn rows(&self) -> BTreeMap<String, Map<String, J>> {
        let now = now();
        let mut out = BTreeMap::new();
        for (k, g) in &self.goals {
            let mut p = Map::new();
            p.insert("summary".into(), json!(format!("Goal {} [{}] {}", k, g.status, head(&g.text, 120))));
            p.insert("project".into(), json!(g.project)); p.insert("text".into(), json!(g.text)); p.insert("status".into(), json!(g.status)); p.insert("parked".into(), json!(g.parked));
            if let Some(n) = g.max_plans { p.insert("max_plans".into(), json!(n)); }
            p.insert("plan_calls".into(), json!(g.plan_calls));
            if let Some(v) = &g.plan { p.insert("plan".into(), v.clone()); }
            if let Some(v) = &g.plan_result { p.insert("plan_result".into(), v.clone()); }
            if let Some(v) = &g.replan { p.insert("replan".into(), json!(v)); }
            if let Some(v) = &g.planned_replan { p.insert("planned_replan".into(), json!(v)); }
            if let Some(v) = &g.plan_prompt { p.insert("plan_prompt".into(), json!(v)); }
            if let Some(v) = &g.plan_msg { p.insert("plan_msg".into(), json!(v)); }
            if let Some(v) = g.plan_asked_ts { p.insert("plan_asked_ts".into(), json!(v)); }
            if let Some(v) = &g.plan_called { p.insert("plan_called".into(), json!(v)); }
            if let Some(v) = &g.plan_chat { p.insert("plan_chat".into(), json!(v)); }
            if let Some(v) = &g.idled { p.insert("idled".into(), json!(v)); }
            if let Some(v) = &g.claim { p.insert("claim".into(), json!(v)); }
            if let Some(v) = &g.report { p.insert("report".into(), json!(v)); }
            if let Some(v) = g.reported_ts { p.insert("reported_ts".into(), json!(v)); }
            if let Some(v) = &g.reported_graph { p.insert("reported_graph".into(), json!(v)); }
            if let Some(v) = g.report_handled_ts { p.insert("report_handled_ts".into(), json!(v)); }
            if let Some(v) = &g.tell { p.insert("tell".into(), json!(v)); }
            p.insert("moving".into(), json!(self.moving(k, now)));
            p.insert("at".into(), json!(g.at));
            out.insert(goal_eid(k), p);
        }
        for (e, t) in &self.tasks {
            let mut p = Map::new();
            p.insert("summary".into(), json!(format!("Task {} [{}] {}", t.key, t.status, head(if t.title.is_empty() { &t.text } else { &t.title }, 120))));
            p.insert("goal".into(), json!(goal_eid(&t.goal))); p.insert("project".into(), json!(self.project_of_goal(&t.goal))); p.insert("key".into(), json!(t.key)); p.insert("title".into(), json!(t.title)); p.insert("text".into(), json!(t.text)); p.insert("status".into(), json!(t.status));
            p.insert("deps".into(), json!(t.deps)); p.insert("blocks".into(), json!(t.blocks)); p.insert("open_blockers".into(), json!(t.deps.len()));
            if let Some(v) = &t.parent { p.insert("parent".into(), json!(v)); }
            if let Some(v) = &t.when { p.insert("when".into(), json!(v)); }
            if t.redo { p.insert("redo".into(), json!(true)); }
            if let Some(v) = &t.finish { p.insert("finish".into(), v.clone()); }
            if let Some(v) = &t.receipt { p.insert("receipt".into(), json!(v)); }
            if let Some(v) = &t.worker_msg { p.insert("worker_msg".into(), json!(v)); }
            if t.runs > 0 { p.insert("runs".into(), json!(t.runs)); }
            if let Some(v) = &t.result { p.insert("result".into(), json!(v)); }
            if let Some(v) = t.started_ts { p.insert("started_ts".into(), json!(v)); }
            if let Some(v) = t.ended_ts { p.insert("ended_ts".into(), json!(v)); }
            if let Some(v) = &t.carry { p.insert("carry".into(), json!(v)); }
            out.insert(e.clone(), p);
            if let Some(i) = issue_of(e, t) { out.insert(format!("{NS}::Issue:{}:{}", t.goal, t.key), i); }
        }
        for (e, d) in &self.decisions {
            if let Some(i) = decision_issue_of(e, d) { out.insert(format!("{NS}::Issue:{}:{}", d.goal, d.key), i); }
        }
        for (e, w) in &self.waits {
            let mut p = Map::new();
            p.insert("summary".into(), json!(format!("Wait {} [{}] {}", w.key, w.status, head(&w.title, 120))));
            p.insert("goal".into(), json!(goal_eid(&w.goal))); p.insert("project".into(), json!(self.project_of_goal(&w.goal))); p.insert("key".into(), json!(w.key)); p.insert("title".into(), json!(w.title)); p.insert("status".into(), json!(w.status));
            p.insert("condition".into(), w.condition.clone()); p.insert("every_s".into(), json!(w.every_s)); p.insert("deadline_min".into(), json!(w.deadline_min));
            p.insert("deps".into(), json!(w.deps)); p.insert("blocks".into(), json!(w.blocks));
            if let Some(v) = w.armed_ts { p.insert("armed_ts".into(), json!(v)); }
            if let Some(v) = w.ended_ts { p.insert("ended_ts".into(), json!(v)); }
            if let Some(v) = w.last_check_ts { p.insert("last_check_ts".into(), json!(v)); }
            if let Some(v) = &w.last_check_result { p.insert("last_check_result".into(), json!(v)); }
            if let Some(v) = &w.receipt { p.insert("receipt".into(), json!(v)); }
            if let Some(v) = &w.escalate { p.insert("escalate".into(), json!(v)); }
            out.insert(e.clone(), p);
        }
        for (e, d) in &self.decisions {
            let mut p = Map::new();
            p.insert("summary".into(), json!(format!("Decision {} [{}] {} ({})", d.key, d.status, head(&d.question, 120), d.decider)));
            p.insert("goal".into(), json!(goal_eid(&d.goal))); p.insert("project".into(), json!(self.project_of_goal(&d.goal)));
            p.insert("key".into(), json!(d.key)); p.insert("name".into(), json!(d.name)); p.insert("question".into(), json!(d.question));
            p.insert("answer".into(), json!(d.summary)); p.insert("status".into(), json!(d.status)); p.insert("decider".into(), json!(d.decider));
            p.insert("options".into(), json!(d.options)); p.insert("deps".into(), json!(d.deps)); p.insert("blocks".into(), json!(d.blocks));
            if let Some(v) = &d.choice { p.insert("choice".into(), json!(v)); }
            if let Some(v) = &d.rationale { p.insert("rationale".into(), json!(v)); }
            if let Some(v) = &d.decided_by { p.insert("decided_by".into(), json!(v)); }
            if let Some(v) = d.decided_ts { p.insert("decided_ts".into(), json!(v)); }
            if d.remember { p.insert("remember".into(), json!(true)); }
            if let Some(v) = d.asked_ts { p.insert("asked_ts".into(), json!(v)); }
            if let Some(v) = d.escalated_ts { p.insert("escalated_ts".into(), json!(v)); }
            if let Some(v) = &d.escalate { p.insert("escalate".into(), json!(v)); }
            if let Some(v) = &d.when { p.insert("when".into(), json!(v)); }
            out.insert(e.clone(), p);
        }
        for (k, pr) in &self.projects {
            let mut p = Map::new();
            p.insert("summary".into(), json!(format!("Project {} [{}] {}", k, pr.status, head(&pr.name, 120))));
            p.insert("key".into(), json!(k)); p.insert("name".into(), json!(pr.name)); p.insert("text".into(), json!(pr.text)); p.insert("status".into(), json!(pr.status)); p.insert("at".into(), json!(pr.at));
            p.insert("goals".into(), json!(self.goals.iter().filter(|(_, g)| &g.project == k).map(|(gk, _)| gk.clone()).collect::<Vec<_>>()));
            p.insert("tasks".into(), json!(self.tasks.iter().filter(|(_, t)| &self.project_of_goal(&t.goal) == k).map(|(e, _)| e.clone()).collect::<Vec<_>>()));
            p.insert("decisions".into(), json!(self.decisions.iter().filter(|(_, d)| &self.project_of_goal(&d.goal) == k).map(|(e, _)| e.clone()).collect::<Vec<_>>()));
            out.insert(project_eid(k), p);
        }
        // THE GOAL INDEX: one normal row the mind can read by id, instead of relying on a foreign class-list read.
        // It is part of the same graph; there is no second channel.
        {
            let mut p = Map::new();
            p.insert("ids".into(), json!(self.goals.keys().cloned().collect::<Vec<_>>()));
            p.insert("projects".into(), json!(self.projects.keys().cloned().collect::<Vec<_>>()));
            p.insert("tasks".into(), json!(self.tasks.keys().cloned().collect::<Vec<_>>()));
            p.insert("decisions".into(), json!(self.decisions.keys().cloned().collect::<Vec<_>>()));
            p.insert("waits".into(), json!(self.waits.keys().cloned().collect::<Vec<_>>()));
            p.insert("results".into(), json!(self.results.keys().cloned().collect::<Vec<_>>()));
            p.insert("summary".into(), json!(self.goals.iter().map(|(k, g)| format!("{} [{}] {}", k, g.status, head(&g.text, 80))).collect::<Vec<_>>()));
            p.insert("at".into(), json!(now));
            out.insert(format!("{NS}::Index:main"), p);
        }
        for (e, r) in &self.results {
            let mut p = Map::new();
            p.insert("summary".into(), json!(format!("Result {} [{}] {}", e, r.outcome, head(&r.receipt, 120))));
            p.insert("name".into(), json!(r.name)); p.insert("task".into(), json!(r.task)); p.insert("goal".into(), json!(r.goal));
            p.insert("outcome".into(), json!(r.outcome)); p.insert("receipt".into(), json!(r.receipt)); p.insert("ts".into(), json!(r.ts));
            if let Some(v) = &r.session { p.insert("session".into(), json!(v)); }
            out.insert(e.clone(), p);
        }
        out
    }

    /// The blocked-goal rule: only owed/running tasks (a run over 15 minutes is stalled), armed waits and open decisions are
    /// moving. An open task/wait is represented by its blockers, so a goal blocked by a failed/stuck task or failed wait is
    /// not "moving forever".
    fn moving(&self, goal: &str, now: f64) -> bool {
        self.tasks.values().any(|t| t.goal == goal && (t.status == "owed" || (t.status == "running" && now - t.started_ts.unwrap_or(now) <= 900.0)))
            || self.waits.values().any(|w| w.goal == goal && w.status == "armed")
            || self.decisions.values().any(|d| d.goal == goal && matches!(d.status.as_str(), "open" | "waiting_user"))
    }
}

fn task_eid_key(goal: &str, key: &str) -> String { format!("{NS}::Task:{goal}:{key}") }


fn default_self_plan() -> Plan {
    Plan { tasks: vec![
        TaskSpec { key: "memory".into(), title: Some("Improve the memory".into()), detail: Some("Read `Pack:Memo.core` props [text] with entity_read and `membrane::GoalState:main` props [state]; write ONE concrete, true improvement to `Pack:Memo.core` text with entity_write {spec: Pack:Memo.core, prop: text, value: <the full pack text>} without deleting the record. End DONE with the receipt.".into()), text: None, after: vec![], blocks: vec![], parent: None, when: None, redo: false },
        TaskSpec { key: "system".into(), title: Some("Improve the system".into()), detail: Some("Read `Peers:seat` props [up, mind] with entity_read (NO text prop), `membrane::Banner:admin:main` props [text], and `Pack:Memo.core` props [text]. Fix ONE concrete issue if safe; otherwise finish DONE with findings and 'no safe change'. Do not invent a missing text prop. End DONE with the receipt.".into()), text: None, after: vec![], blocks: vec![], parent: None, when: None, redo: false },
        TaskSpec { key: "snapshot".into(), title: Some("Write snapshots of what the graph learned".into()), detail: Some("Notes live in `SqlSource:memory`. Read `SqlQuery:mem_notes` [rows] (newest notes; each is `SqlRow:row:mem_notes:<id>`) and `membrane::GoalState:main` [state]. Pick ONE fact or decision (with its reason) on the graph that is not yet a note and add it: write `SqlQuery:mem_add`.run = {id: <new id>, args: [<topic>, <text>, <time>]}, then read `SqlQuery:mem_add` [changes] (must be 1). End DONE with the receipt.".into()), text: None, after: vec![], blocks: vec![], parent: None, when: None, redo: false },
    ], waits: vec![], cards: vec![], decisions: vec![], drop: vec![] }
}

fn default_plan() -> Plan {
    Plan { tasks: vec![
        TaskSpec { key: "plan".into(), title: Some("Plan this goal".into()), detail: Some("Read the goal and write a concrete plan back onto the goal (the plan property), then end with DONE.".into()), text: None, after: vec![], blocks: vec![], parent: None, when: None, redo: false },
        TaskSpec { key: "implement".into(), title: Some("Implement the plan".into()), detail: Some("Do the plan; end with DONE and a receipt, or FAILED/STUCK/SPLIT.".into()), text: None, after: vec!["plan".into()], blocks: vec![], parent: None, when: None, redo: false },
        TaskSpec { key: "update".into(), title: Some("Record the outcome".into()), detail: Some("Record what changed, update the goal, and close it; end with DONE.".into()), text: None, after: vec!["implement".into()], blocks: vec![], parent: None, when: None, redo: false },
    ], waits: vec![], cards: vec![], decisions: vec![], drop: vec![] }
}

fn validate_plan(p: &Plan, s: &State, goal: &str) -> Result<(), String> {
    let mut keys = HashSet::new();
    for k in p.tasks.iter().map(|t| &t.key).chain(p.waits.iter().map(|w| &w.key))
        .chain(p.cards.iter().map(|c| &c.key)).chain(p.decisions.iter().map(|d| &d.key)) {
        if !key_ok(k) { return Err(format!("plan: `{k}`: a key is letters, digits, _ . - (no colon)")) }
        if !keys.insert(k.clone()) { return Err(format!("plan: `{k}` is listed twice")) }
    }
    let mut kinds: HashMap<String, String> = HashMap::new();
    for t in &p.tasks { kinds.insert(t.key.clone(), task_eid(goal, &t.key)); }
    for w in &p.waits { kinds.insert(w.key.clone(), wait_eid(goal, &w.key)); }
    for c in &p.cards { kinds.insert(c.key.clone(), card_eid(goal, &c.key)); }
    for c in &p.decisions { kinds.insert(c.key.clone(), card_eid(goal, &c.key)); }
    for (e, t) in s.tasks.iter().filter(|(_, t)| t.goal == goal) { kinds.entry(t.key.clone()).or_insert_with(|| e.clone()); }
    for (e, w) in s.waits.iter().filter(|(_, w)| w.goal == goal) { kinds.entry(w.key.clone()).or_insert_with(|| e.clone()); }
    for (e, d) in s.decisions.iter().filter(|(_, d)| d.goal == goal) { kinds.entry(d.key.clone()).or_insert_with(|| e.clone()); }
    let node = |k: &str| if k.contains(':') { k.to_string() } else { kinds.get(k).cloned().unwrap_or_else(|| task_eid(goal, k)) };
    let decision_ref = |k: &str| -> Result<String, String> {
        let eid = if k.contains(':') { k.to_string() } else { kinds.get(k).cloned().ok_or_else(|| format!("plan: `{k}` is not a known decision"))? };
        if !eid.contains("::Decision:") { return Err(format!("plan: `{k}` is not a decision")) }
        Ok(eid)
    };
    let mut edges: Vec<(String, String)> = Vec::new();
    for t in &p.tasks {
        if t.title.as_deref().unwrap_or("").trim().is_empty() && t.text.as_deref().unwrap_or("").trim().is_empty() && t.detail.as_deref().unwrap_or("").trim().is_empty() { return Err(format!("plan: task `{}` needs a title or text", t.key)) }
        for a in t.after.iter().chain(t.blocks.iter()) { if !a.contains(':') && !keys.contains(a) && !kinds.contains_key(a) { return Err(format!("plan: task `{}` names `{a}`, which is not in the plan", t.key)) } }
        for a in &t.after { edges.push((node(a), task_eid(goal, &t.key))); }
        for b in &t.blocks { edges.push((task_eid(goal, &t.key), node(b))); }
        if let Some(w) = &t.when {
            if w.equals.trim().is_empty() { return Err(format!("plan: task `{}` when.equals is empty", t.key)) }
            let d = decision_ref(&w.decision)?;
            edges.push((d, task_eid(goal, &t.key)));
        }
    }
    for w in &p.waits {
        if !w.condition.is_object() || w.every_s < 10 || w.deadline_min == 0 { return Err(format!("plan: wait `{}` needs a condition {{field, prop, equals}}, every_s (at least 10) and deadline_min (above 0)", w.key)) }
        for a in w.after.iter().chain(w.blocks.iter()) { if !a.contains(':') && !keys.contains(a) && !kinds.contains_key(a) { return Err(format!("plan: wait `{}` names `{a}`, which is not in the plan", w.key)) } }
        for a in &w.after { edges.push((node(a), wait_eid(goal, &w.key))); }
        for b in &w.blocks { edges.push((wait_eid(goal, &w.key), node(b))); }
    }
    for (c, def_decider) in p.cards.iter().map(|c| (c, "user")).chain(p.decisions.iter().map(|d| (d, "planner"))) {
        let decider = c.decider.as_deref().unwrap_or(def_decider);
        if !matches!(decider, "planner" | "memo" | "user") { return Err(format!("plan: decision `{}` has an unknown decider `{decider}` (planner, memo or user)", c.key)) }
        if c.options.iter().any(|o| o.trim().is_empty()) { return Err(format!("plan: decision `{}` has an empty option", c.key)) }
        for a in c.after.iter().chain(c.blocks.iter()) { if !a.contains(':') && !keys.contains(a) && !kinds.contains_key(a) { return Err(format!("plan: decision `{}` names `{a}`, which is not in the plan", c.key)) } }
        for a in &c.after { edges.push((node(a), card_eid(goal, &c.key))); }
        for b in &c.blocks { edges.push((card_eid(goal, &c.key), node(b))); }
        if let Some(w) = &c.when {
            if w.equals.trim().is_empty() { return Err(format!("plan: decision `{}` when.equals is empty", c.key)) }
            let d = decision_ref(&w.decision)?;
            edges.push((d, card_eid(goal, &c.key)));
        }
    }
    for (e, t) in s.tasks.iter().filter(|(_, t)| t.goal == goal) {
        for b in &t.blocks { edges.push((e.clone(), b.clone())); }
        if let Some(w) = &t.when { edges.push((w.decision.clone(), e.clone())); }
    }
    for (e, w) in s.waits.iter().filter(|(_, w)| w.goal == goal) { for b in &w.blocks { edges.push((e.clone(), b.clone())); } }
    for (e, d) in s.decisions.iter().filter(|(_, d)| d.goal == goal) {
        for b in &d.blocks { edges.push((e.clone(), b.clone())); }
        if let Some(w) = &d.when { edges.push((w.decision.clone(), e.clone())); }
    }
    let mut g: HashMap<String, Vec<String>> = HashMap::new();
    let mut nodes: HashSet<String> = HashSet::new();
    for (a, b) in edges { g.entry(a.clone()).or_default().push(b.clone()); nodes.insert(a); nodes.insert(b); }
    let mut st: HashMap<String, u8> = HashMap::new();
    fn dfs(n: &str, edges: &HashMap<String, Vec<String>>, st: &mut HashMap<String, u8>) -> Result<(), String> {
        match st.get(n) { Some(1) => return Err(format!("plan: a cycle reaches `{n}`")), Some(2) => return Ok(()), _ => {} }
        st.insert(n.into(), 1);
        for d in edges.get(n).into_iter().flatten() { dfs(d, edges, st)?; }
        st.insert(n.into(), 2); Ok(())
    }
    for n in &nodes { dfs(n, &g, &mut st)?; }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    fn tmp() -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("goals-state-{}-{}-{}", std::process::id(), n, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()))
    }

    fn open() -> (PathBuf, State) { let p = tmp(); let s = State::open(&p).unwrap(); (p, s) }

    #[test]
    fn the_permanent_goal_has_three_passes_improve_the_system_maintain_the_memory_and_write_snapshots() {
        let plan = default_self_plan();
        let keys: Vec<&str> = plan.tasks.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, ["memory", "system", "snapshot"]);
        let snap = plan.tasks.iter().find(|t| t.key == "snapshot").unwrap();
        assert_eq!(snap.title.as_deref(), Some("Write snapshots of what the graph learned"));
        let d = snap.detail.as_deref().unwrap();
        for need in ["SqlSource:memory", "SqlQuery:mem_add", "SqlQuery:mem_notes", "SqlRow:row:mem_notes", "End DONE with the receipt"] { assert!(d.contains(need), "the task says {need:?}: {d}"); }
        assert!(!d.contains("File:") && !d.contains("data folder"), "it names no path it cannot know: the memory source is declared by the launcher");
        assert!(!d.contains("CREATE TABLE") && !d.contains("rows_table"), "the queries are seeded by the seat's memory pack at every start (nothing written by hand survives a restart): the task only adds a note and reads the list");
        assert!(!d.contains("Pack:Memo.core"), "it never touches the pack the memory pass edits (two passes would overwrite each other)");
    }

    #[test]
    fn a_pass_the_permanent_goal_lacks_is_added_while_the_others_keep_running() {
        // Memo (2026-12-15): "my default goal doesn't have the snapshot instructions": it re-planned only when its passes ended, and two were still active
        let (p, mut s) = open();
        s.sync_default(1.0).unwrap();
        s.tasks.remove("goals::Task:default:snapshot");
        s.tasks.get_mut("goals::Task:default:memory").unwrap().status = "running".into();
        assert!(s.sync_default(2.0).unwrap(), "something was added");
        assert!(s.tasks.contains_key("goals::Task:default:snapshot"), "the missing pass is there");
        assert_eq!(s.tasks["goals::Task:default:memory"].status, "running", "a running pass is not touched");
        assert!(!s.sync_default(3.0).unwrap(), "and nothing more is added the next beat");
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn a_default_pass_whose_text_changed_is_refreshed_unless_it_is_running_and_a_stuck_one_is_tried_again() {
        // the snapshot pass was rewritten while the live one sat stuck on the old text (2026-12-16): a pass that is not running takes the plan's current text
        let (p, mut s) = open();
        s.sync_default(1.0).unwrap();
        let snap = "goals::Task:default:snapshot";
        s.tasks.get_mut(snap).unwrap().text = "OLD TEXT".into();
        s.tasks.get_mut(snap).unwrap().status = "stuck".into();
        s.tasks.get_mut(snap).unwrap().receipt = Some("it needed a path".into());
        s.tasks.get_mut("goals::Task:default:memory").unwrap().status = "running".into();
        s.tasks.get_mut("goals::Task:default:memory").unwrap().text = "OLD MEMORY TEXT".into();
        assert!(s.sync_default(2.0).unwrap(), "something was refreshed");
        assert_ne!(s.tasks[snap].text, "OLD TEXT", "the stuck pass has the plan's text");
        assert_eq!(s.tasks[snap].status, "owed", "and is tried again");
        assert_eq!(s.tasks["goals::Task:default:memory"].text, "OLD MEMORY TEXT", "a running pass is not touched");
        assert!(!s.sync_default(3.0).unwrap(), "nothing more the next beat");
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn the_permanent_goal_cannot_be_closed_or_parked() {
        // the default goal is the permanent one (operator 2026-12-15): it is always there, always open, always worked
        let (p, mut s) = open();
        s.sync_default(1.0).unwrap();
        assert!(s.apply("goals::Goal:default", "close", &json!(true)).is_err(), "closing it is refused, with a reason");
        assert!(s.apply("goals::Goal:default", "park", &json!(true)).is_err(), "parking it is refused");
        assert_eq!(s.goals[DEFAULT_GOAL].status, "open");
        assert!(!s.goals[DEFAULT_GOAL].parked);
        assert!(s.apply("goals::Goal:default", "close", &json!(false)).is_ok(), "reopening is harmless");
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn a_stuck_task_is_published_as_an_issue_with_a_retry_and_a_skip() {
        // the operator clicked a stalled worker and the panel had nothing to offer (2026-12-15): the peer says what is wrong and what can be done, as an `Issue` row whose buttons are writes of its own task
        let (p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "ship it"})).unwrap();
        s.tasks.get_mut("goals::Task:g:plan").unwrap().status = "stuck".into();
        s.tasks.get_mut("goals::Task:g:plan").unwrap().title = "Plan the work".into();
        s.tasks.get_mut("goals::Task:g:plan").unwrap().receipt = Some("the pack read came back cut".into());
        let rows = s.rows();
        let i = rows.get("goals::Issue:g:plan").expect("a stuck task has an issue");
        assert_eq!(i["peer"], "goals");
        assert!(i["title"].as_str().unwrap().contains("Plan the work"), "{:?}", i["title"]);
        assert!(i["text"].as_str().unwrap().contains("the pack read came back cut"), "the reason is said: {:?}", i["text"]);
        let acts = i["actions"].as_array().unwrap();
        assert_eq!(acts[0]["write"], json!({"spec": "goals::Task:g:plan", "prop": "redo", "value": true}), "retry is the task's own redo");
        assert_eq!(acts[1]["write"], json!({"spec": "goals::Task:g:plan", "prop": "drop", "value": true}), "skip is the task's own drop");
        assert!(acts.iter().all(|a| a["label"].as_str().map_or(false, |l| !l.is_empty())));
        assert!(rows.get("goals::Issue:g:implement").is_none(), "a task that is not stuck has none");
        let gs = s.goal_state();
        assert_eq!(gs["issues"][0]["title"], i["title"], "the compact state the page reads carries the same issue");
        assert_eq!(gs["issues"].as_array().unwrap().len(), 1);
        s.tasks.get_mut("goals::Task:g:plan").unwrap().status = "done".into();
        assert!(s.goal_state()["issues"].as_array().unwrap().is_empty());
        assert!(s.rows().get("goals::Issue:g:plan").is_none(), "it goes when the task is no longer stuck");
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn a_goal_without_a_plan_gets_the_default_three_tasks_and_survives_a_reload() {
        let (p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "ship it"})).unwrap();
        let g = &s.goals["g"];
        assert_eq!(g.status, "open");
        assert_eq!(s.tasks.len(), 3);
        assert_eq!(s.tasks["goals::Task:g:plan"].status, "owed");
        assert_eq!(s.tasks["goals::Task:g:implement"].status, "open");
        let r = State::open(&p).unwrap();
        assert_eq!(r.goals["g"].text, "ship it");
        assert_eq!(r.tasks.len(), 3, "the default plan is durable");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_plan_that_names_full_eids_is_normalized_to_short_keys() {
        let (_p, mut s) = open();
        let plan = json!({"text": "x", "plan": {"tasks": [
            {"key": "goals::Task:g:a", "text": "first"},
            {"key": "goals::Task:g:b", "text": "second", "after": ["goals::Task:g:a"]}
        ]}});
        s.apply("goals::Goal:g", "create", &plan).unwrap();
        assert_eq!(s.tasks["goals::Task:g:a"].status, "owed");
        assert_eq!(s.tasks["goals::Task:g:b"].deps, vec!["goals::Task:g:a"]);
        assert!(s.tasks.get("goals::Task:g:goals::Task:g:a").is_none());
    }

    #[test]
    fn a_plan_is_validated_whole_and_a_bad_cycle_changes_nothing() {
        let (_p, mut s) = open();
        let bad = json!({"plan": {"tasks": [{"key":"a","text":"a","after":["b"]},{"key":"b","text":"b","after":["a"]}]}, "text":"x"});
        let e = s.apply("goals::Goal:g", "create", &bad).unwrap_err();
        assert!(e.contains("cycle"), "{e}");
        assert!(!s.goals.contains_key("g"), "a refused plan creates nothing");
    }

    #[test]
    fn a_supplied_plan_and_readiness_are_applied() {
        let (_p, mut s) = open();
        let plan = json!({"plan": {"tasks": [{"key":"a","text":"a"},{"key":"b","text":"b","after":["a"]},{"key":"c","text":"c","blocks":["b"]}]}, "text":"x", "max_plans": 2});
        s.apply("goals::Goal:g", "create", &plan).unwrap();
        assert_eq!(s.tasks["goals::Task:g:a"].status, "owed");
        assert_eq!(s.tasks["goals::Task:g:b"].status, "open");
        assert_eq!(s.tasks["goals::Task:g:c"].status, "owed", "blocks b: c is owed, b waits on c");
        s.tasks.get_mut("goals::Task:g:a").unwrap().status = "done".into();
        s.tasks.get_mut("goals::Task:g:c").unwrap().status = "done".into();
        s.recompute("g");
        assert_eq!(s.tasks["goals::Task:g:b"].status, "owed", "both a and c are finished");
    }

    #[test]
    fn a_refused_write_does_not_change_the_goal() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        assert!(s.apply("goals::Goal:g", "status", &json!("closed")).is_err());
        assert_eq!(s.goals["g"].status, "open");
        assert!(s.apply("other::Goal:g", "text", &json!("x")).is_err());
    }

    #[test]
    fn a_taken_task_runs_and_its_done_verdict_unblocks_the_next_task() {
        let (p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        let e = s.pump(1).unwrap().expect("the plan task is owed");
        assert_eq!(e, "goals::Task:g:plan");
        assert_eq!(s.tasks[&e].status, "running");
        s.worker_reply(&e, "read the goal\nDONE wrote the plan", Some("sess-1")).unwrap();
        assert_eq!(s.tasks[&e].status, "done");
        assert_eq!(s.tasks[&e].receipt.as_deref(), Some("wrote the plan"));
        assert_eq!(s.tasks["goals::Task:g:implement"].status, "owed", "finishing unblocks the next task");
        let r = State::open(&p).unwrap();
        let res = r.results["goals::Result:g:plan:1"].clone();
        assert_eq!(res.outcome, "done");
        assert_eq!(res.receipt, "wrote the plan");
        assert_eq!(res.session.as_deref(), Some("sess-1"));
        assert_eq!(res.task, "goals::Task:g:plan");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_reply_without_a_verdict_continues_twice_then_is_put_back_for_good() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        let e = s.pump(1).unwrap().unwrap();
        s.worker_reply(&e, "still working", None).unwrap();
        assert_eq!(s.tasks[&e].status, "owed");
        assert_eq!(s.tasks[&e].continues, 1);
        assert_eq!(s.tasks[&e].carry.as_deref(), Some("still working"));
        s.take(&e).unwrap();
        s.worker_reply(&e, "still working again", None).unwrap();
        assert_eq!(s.tasks[&e].continues, 2);
        for round in 1..=6u32 {
            s.take(&e).unwrap();
            s.worker_reply(&e, "no verdict at all", None).unwrap();
            assert_eq!(s.tasks[&e].status, "owed", "a task that ended with no verdict is tried again by itself, however often (retry {round})");
            assert_eq!(s.tasks[&e].retries, round);
            assert_eq!(s.tasks[&e].continues, 0, "with a fresh set of continues");
            s.take(&e).unwrap();
            s.worker_reply(&e, "still going", None).unwrap(); s.take(&e).unwrap(); s.worker_reply(&e, "still going", None).unwrap();
        }
        s.take(&e).unwrap();
        s.worker_reply(&e, "STUCK need a decision", None).unwrap();
        assert_eq!(s.tasks[&e].status, "stuck", "only a verdict that says so makes a task stuck");
        assert_eq!(s.tasks[&e].retries, 0, "a manual redo starts with a fresh count");
    }

    #[test]
    fn an_empty_reply_is_retried_and_a_verdict_ends_the_task_after_a_retry() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        let e = s.pump(1).unwrap().unwrap();
        s.worker_reply(&e, "", None).unwrap();                       // an empty reply says nothing: a retry, not a stuck
        assert_eq!(s.tasks[&e].status, "owed"); assert_eq!(s.tasks[&e].retries, 1);
        s.take(&e).unwrap();
        s.worker_reply(&e, "DONE the receipt", None).unwrap();
        assert_eq!(s.tasks[&e].status, "done", "a verdict after a retry ends it as the verdict says");
        assert_eq!(s.tasks[&e].retries, 0);
    }

    #[test]
    fn a_running_task_is_reowed_and_a_full_pool_takes_nothing() {
        let (_p, mut s) = open();
        let plan = json!({"plan": {"tasks": [{"key":"a","text":"a"},{"key":"b","text":"b"}]}, "text":"x"});
        s.apply("goals::Goal:g", "create", &plan).unwrap();
        let a = s.pump(1).unwrap().unwrap();
        assert_eq!(a, "goals::Task:g:a");
        assert!(s.pump(1).unwrap().is_none(), "the slot is full");
        s.reowe(&a).unwrap();
        assert_eq!(s.tasks[&a].status, "owed");
        assert_eq!(s.pump(2).unwrap().as_deref(), Some("goals::Task:g:a"));
    }

    #[test]
    fn a_split_parent_closes_when_its_sub_task_is_done() {
        let (_p, mut s) = open();
        let plan = json!({"plan": {"tasks": [{"key":"p","text":"parent"},{"key":"c","text":"child","parent":"p"}]}, "text":"x"});
        s.apply("goals::Goal:g", "create", &plan).unwrap();
        assert_eq!(s.tasks["goals::Task:g:p"].status, "split");
        let c = s.pump(1).unwrap().expect("the sub-task is owed");
        assert_eq!(c, "goals::Task:g:c");
        s.worker_reply(&c, "DONE did the child work", None).unwrap();
        assert_eq!(s.tasks["goals::Task:g:p"].status, "done");
        assert_eq!(s.tasks["goals::Task:g:p"].receipt.as_deref(), Some("its sub-tasks are done"));
    }

    #[test]
    fn boot_sends_a_running_task_back_to_the_pool() {
        let (p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        let e = s.pump(1).unwrap().unwrap();
        assert_eq!(s.tasks[&e].status, "running");
        drop(s);
        let r = State::open(&p).unwrap();
        assert_eq!(r.tasks[&e].status, "owed");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn finishing_a_task_asks_the_goal_to_replan_and_a_plan_answers_it() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        let e = s.pump(1).unwrap().unwrap();
        s.worker_reply(&e, "DONE wrote it", None).unwrap();
        assert_eq!(s.goals["g"].replan.as_deref(), Some("task goals::Task:g:plan done"));
        s.apply("goals::Goal:g", "plan", &json!({"tasks":[{"key":"next","text":"next"}]})).unwrap();
        assert_eq!(s.goals["g"].planned_replan.as_deref(), Some("task goals::Task:g:plan done"), "the plan answers the replan");
    }

    #[test]
    fn a_wait_that_holds_is_done_and_unblocks_its_task() {
        let (_p, mut s) = open();
        let plan = json!({"plan": {"tasks": [{"key":"b","text":"b","after":["w"]}],
            "waits": [{"key":"w","title":"ci","condition":{"field":"X","prop":"status","equals":"green"},"every_s":10,"deadline_min":1}]}, "text":"x"});
        s.apply("goals::Goal:g", "create", &plan).unwrap();
        let w = "goals::Wait:g:w";
        assert_eq!(s.waits[w].status, "armed");
        assert_eq!(s.tasks["goals::Task:g:b"].status, "open");
        let t = s.waits[w].armed_ts.unwrap();
        s.check_wait(w, &json!("green"), t + 10.0).unwrap();
        assert_eq!(s.waits[w].status, "done");
        assert_eq!(s.tasks["goals::Task:g:b"].status, "owed");
    }

    #[test]
    fn notices_push_a_quiet_report_and_a_failed_wait_once() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        for e in ["goals::Task:g:plan", "goals::Task:g:implement", "goals::Task:g:update"] {
            s.take(e).unwrap();
            s.worker_reply(e, "DONE did it", None).unwrap();
        }
        let g = s.goals.get_mut("g").unwrap();
        g.planned_replan = g.replan.clone();
        let n = s.notices(now()).unwrap();
        assert!(n.iter().any(|(goal, text)| goal == "g" && text.contains("nothing moving")), "{n:?}");
        assert!(s.notices(now()).unwrap().is_empty(), "a report is told once");

        let (_p2, mut s2) = open();
        let plan = json!({"plan": {"waits": [{"key":"w","title":"ci","condition":{"field":"X","prop":"status","equals":"green"},"every_s":10,"deadline_min":1}]}, "text":"x"});
        s2.apply("goals::Goal:g", "create", &plan).unwrap();
        let w = "goals::Wait:g:w";
        let t = s2.waits[w].armed_ts.unwrap();
        s2.check_wait(w, &json!("red"), t + 61.0).unwrap();
        let n = s2.notices(now()).unwrap();
        assert!(n.iter().any(|(goal, text)| goal == "g" && text.contains("wait") && text.contains("failed")), "{n:?}");
        assert!(s2.notices(now()).unwrap().is_empty(), "a tell is told once");
    }

    #[test]
    fn a_wait_past_its_deadline_fails_and_asks_for_a_replan() {
        let (_p, mut s) = open();
        let plan = json!({"plan": {"waits": [{"key":"w","title":"ci","condition":{"field":"X","prop":"status","equals":"green"},"every_s":10,"deadline_min":1}]}, "text":"x"});
        s.apply("goals::Goal:g", "create", &plan).unwrap();
        let w = "goals::Wait:g:w";
        let t = s.waits[w].armed_ts.unwrap();
        s.check_wait(w, &json!("red"), t + 61.0).unwrap();
        assert_eq!(s.waits[w].status, "failed");
        assert!(s.waits[w].receipt.as_deref().unwrap().contains("unmet after 1 min"));
        assert!(s.waits[w].escalate.is_some());
        assert_eq!(s.goals["g"].replan.as_deref(), Some("wait goals::Wait:g:w failed"));
    }

    #[test]
    fn a_quiet_goal_reports_once() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        assert!(s.report_due("g", now()).is_none(), "the plan task is owed");
        for e in ["goals::Task:g:plan", "goals::Task:g:implement", "goals::Task:g:update"] {
            s.take(e).unwrap();
            s.worker_reply(e, "DONE did it", None).unwrap();
        }
        assert!(s.report_due("g", now()).is_none(), "the last replan is unanswered");
        let g = s.goals.get_mut("g").unwrap();
        g.planned_replan = g.replan.clone();
        let text = s.report("g", now()).unwrap().expect("quiet now");
        assert!(text.contains("nothing moving"), "{text}");
        assert!(s.report("g", now()).unwrap().is_none(), "the same graph is not told twice");
    }

    #[test]
    fn a_replan_keeps_existing_state_and_only_reruns_stuck_or_redo() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"plan": {"tasks": [{"key":"a","text":"a"},{"key":"b","text":"b","after":["a"]}]}, "text":"x"})).unwrap();
        let a = "goals::Task:g:a";
        s.take(a).unwrap();
        s.worker_reply(a, "DONE did a", None).unwrap();
        assert_eq!(s.tasks[a].status, "done");
        assert_eq!(s.tasks["goals::Task:g:b"].status, "owed");
        s.apply("goals::Goal:g", "plan", &json!({"tasks":[{"key":"a","text":"a"},{"key":"b","text":"b","after":["a"]},{"key":"c","text":"c","after":["b"]}]})).unwrap();
        assert_eq!(s.tasks[a].status, "done", "a listed again keeps its state");
        assert_eq!(s.tasks["goals::Task:g:b"].status, "owed", "an owed task is not demoted");
        assert_eq!(s.tasks["goals::Task:g:c"].status, "open");
        assert_eq!(s.tasks["goals::Task:g:b"].deps, vec!["goals::Task:g:a".to_string()]);
        assert_eq!(s.tasks["goals::Task:g:c"].deps, vec!["goals::Task:g:b".to_string()]);
        s.apply("goals::Goal:g", "plan", &json!({"tasks":[{"key":"a","text":"a","redo":true}]})).unwrap();
        assert_eq!(s.tasks[a].status, "owed", "redo runs a done task again");
    }

    #[test]
    fn a_plan_that_closes_a_cycle_through_an_earlier_plan_is_refused() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"plan": {"tasks": [{"key":"a","text":"a"},{"key":"b","text":"b","after":["a"]}]}, "text":"x"})).unwrap();
        let e = s.apply("goals::Goal:g", "plan", &json!({"tasks":[{"key":"a","text":"a","after":["b"]}]})).unwrap_err();
        assert!(e.contains("cycle"), "{e}");
        assert_eq!(s.tasks["goals::Task:g:a"].status, "owed", "the refused plan changed nothing");
        assert_eq!(s.tasks["goals::Task:g:b"].status, "open");
    }

    #[test]
    fn an_idle_goal_calls_the_planner_once_and_its_reply_answers_the_reason() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text":"x","plan":{"tasks":[],"waits":[],"cards":[]}})).unwrap();
        assert!(s.plan_due("g").is_none(), "nothing pending yet");
        s.tick(1.0).unwrap();
        let reason = s.goals["g"].replan.clone().expect("the reflex asked");
        assert!(reason.starts_with("idle "), "{reason}");
        assert_eq!(s.goals["g"].plan_calls, 2, "the supplied plan was pass 1, the reflex pass 2");
        assert_eq!(s.goals["g"].plan_called.as_deref(), Some(reason.as_str()));
        assert!(s.goals["g"].plan_prompt.as_deref().unwrap().contains("PLANNER for goal"));
        assert!(s.plan_due("g").is_some());
        let calls = s.goals["g"].plan_calls;
        s.tick(2.0).unwrap();
        assert_eq!(s.goals["g"].plan_calls, calls, "a pending reason is called once");
        s.planner_reply("g", "PLANNED k1\nFULFILLED all green").unwrap();
        assert_eq!(s.goals["g"].claim.as_deref(), Some("all green"));
        assert_eq!(s.goals["g"].planned_replan.as_deref(), Some(reason.as_str()));
        assert!(s.plan_due("g").is_none(), "the reason is answered");
    }

    #[test]
    fn the_planner_ceiling_stops_a_call() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text":"x","max_plans":1,"plan":{"tasks":[],"waits":[],"cards":[]}})).unwrap();
        s.tick(1.0).unwrap();
        assert_eq!(s.goals["g"].plan_calls, 1, "max_plans 1 is already used");
        assert!(s.goals["g"].replan.is_none(), "a capped goal is not called");
        assert!(s.plan_due("g").is_none());
    }

    #[test]
    fn a_planner_pass_lost_at_boot_is_asked_again() {
        let (p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text":"x","plan":{"tasks":[],"waits":[],"cards":[]}})).unwrap();
        s.tick(1.0).unwrap();
        assert_eq!(s.goals["g"].plan_calls, 2);
        s.goals.get_mut("g").unwrap().plan_msg = Some("lane-1".into());
        s.save().unwrap();
        drop(s);
        let r = State::open(&p).unwrap();
        assert!(r.goals["g"].plan_msg.is_none(), "the lost lane is dropped");
        assert_eq!(r.goals["g"].plan_calls, 3, "the lost pass is asked again");
        assert!(r.goals["g"].plan_prompt.is_some());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_pending_reason_is_taken_once_and_worker_text_names_the_task() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text":"x","plan":{"tasks":[],"waits":[],"cards":[]}})).unwrap();
        assert!(s.begin_plan(1.0).unwrap().is_none(), "no reason yet");
        s.tick(1.0).unwrap();
        let (goal, prompt) = s.begin_plan(2.0).unwrap().expect("the planner is due");
        assert_eq!(goal, "g");
        assert!(prompt.contains("PLANNER for goal"));
        assert!(s.begin_plan(3.0).unwrap().is_none(), "a turn is in flight");
        s.planner_reply("g", "UNCHANGED nothing to do").unwrap();
        assert!(s.begin_plan(4.0).unwrap().is_none(), "the reason is answered");

        let (_p2, mut w) = open();
        w.apply("goals::Goal:h", "create", &json!({"text":"x"})).unwrap();
        let t = w.pump(1).unwrap().unwrap();
        let text = w.worker_text(&t).unwrap();
        assert!(text.contains(&t) && text.contains("Task goals::Task"), "{text}");
        assert!(text.contains("DONE"), "the verdict format is in the prompt");
    }

    #[test]
    fn a_forwarded_create_makes_a_goal_and_a_null_death_removes_it() {
        let (_p, mut s) = open();
        let birth = json!({"cls":"Goal","props":{"text":"ship it","max_plans":2}});
        s.apply("goals::Goal:g", "", &birth).unwrap();
        assert_eq!(s.goals["g"].text, "ship it");
        assert_eq!(s.goals["g"].max_plans, Some(2));
        assert_eq!(s.tasks.len(), 3, "the default plan is seeded");
        s.apply("goals::Goal:g", "", &J::Null).unwrap();
        assert!(!s.goals.contains_key("g"));
        assert!(s.tasks.is_empty(), "the goal's nodes go with it");
    }

    #[test]
    fn the_first_property_write_makes_the_goal_without_a_default_plan() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "text", &json!("ship it")).unwrap();
        assert_eq!(s.goals["g"].text, "ship it");
        assert!(s.tasks.is_empty(), "an explicit plan can still follow; nothing was seeded");
        s.apply("goals::Goal:g", "max_plans", &json!(2)).unwrap();
        assert_eq!(s.goals["g"].max_plans, Some(2));
        s.apply("goals::Goal:g", "plan", &json!({"tasks":[{"key":"a","text":"a"}]})).unwrap();
        assert_eq!(s.tasks["goals::Task:g:a"].status, "owed");
    }
    #[test]
    fn the_default_goal_is_a_regular_goal_worked_alongside_others() {
        let (_p, mut s) = open();
        assert!(s.sync_default(now()).unwrap());
        assert!(s.goals.contains_key(DEFAULT_GOAL), "the default goal exists");
        assert_eq!(s.goals[DEFAULT_GOAL].text, DEFAULT_TEXT);
        assert!(s.tasks.values().any(|t| t.goal == DEFAULT_GOAL), "the default goal carries a fixed self-improvement plan");
        s.apply("goals::Goal:real", "create", &json!({"text": "do real work"})).unwrap();
        s.sync_default(now()).unwrap();
        assert!(s.goals.contains_key(DEFAULT_GOAL) && !s.goals[DEFAULT_GOAL].parked, "a real open goal does not park the default");
        let taken = s.pump(3).unwrap().expect("workers take an owed task");
        assert!(taken.starts_with("goals::Task:default:"), "the default task is taken alongside the real goal: {taken}");
        s.apply("goals::Goal:real", "close", &json!(true)).unwrap();
        s.sync_default(now()).unwrap();
        assert!(s.goals.contains_key(DEFAULT_GOAL) && !s.goals[DEFAULT_GOAL].parked, "it stays open when the real goal closes");
    }

    #[test]
    fn taking_a_task_counts_the_attempt_before_it_finishes() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text":"x","plan":{"tasks":[{"key":"a","text":"a"}]}})).unwrap();
        let e=s.pump(1).unwrap().unwrap();
        assert_eq!(s.tasks[&e].status,"running");
        assert_eq!(s.tasks[&e].runs,1,"a running task shows its started attempt");
        s.worker_reply(&e,"DONE did it",None).unwrap();
        assert_eq!(s.tasks[&e].runs,1);
        assert!(s.results.contains_key("goals::Result:g:a:1"));
    }


    #[test]
    fn decision_tree_branches_on_choices_and_skips_the_untaken_branch() {
        let (_p, mut s) = open();
        let plan = json!({"text":"ship","plan":{
            "decisions":[
                {"key":"d1","question":"which db?","options":["sqlite","pg"],"decider":"planner"},
                {"key":"d2","question":"pg version?","options":["15","16"],"decider":"planner","when":{"decision":"d1","equals":"pg"}},
                {"key":"d15","question":"pg15 only?","options":["yes","no"],"decider":"planner","when":{"decision":"d2","equals":"15"}}
            ],
            "tasks":[
                {"key":"t_sqlite","text":"use sqlite","when":{"decision":"d1","equals":"sqlite"}},
                {"key":"t_pg","text":"use pg","when":{"decision":"d1","equals":"pg"}},
                {"key":"t_pg16","text":"pg16 work","when":{"decision":"d2","equals":"16"}}
            ]
        }});
        s.apply("goals::Goal:g","create",&plan).unwrap();
        let d1="goals::Decision:g:d1";
        let d2="goals::Decision:g:d2";
        assert_eq!(s.decisions[d1].status,"open");
        assert_eq!(s.decisions[d2].status,"open");
        assert_eq!(s.tasks["goals::Task:g:t_sqlite"].status,"open");
        assert_eq!(s.tasks["goals::Task:g:t_pg"].status,"open");
        assert!(s.planner_text("g").contains("which db?"), "the planner sees the decision");
        s.apply_planner_decisions("g", &json!([{"key":"d1","choice":"pg","rationale":"the goal is postgres"}])).unwrap();
        assert_eq!(s.decisions[d1].status,"decided");
        assert_eq!(s.decisions[d1].choice.as_deref(), Some("pg"));
        assert_eq!(s.decisions[d1].decided_by.as_deref(), Some("planner"));
        assert_eq!(s.tasks["goals::Task:g:t_sqlite"].status,"skipped");
        assert_eq!(s.tasks["goals::Task:g:t_pg"].status,"owed");
        assert_eq!(s.decisions[d2].status,"open", "the child decision becomes ready");
        s.apply_planner_decisions("g", &json!([{"key":"d2","choice":"16"}])).unwrap();
        assert_eq!(s.tasks["goals::Task:g:t_pg16"].status,"owed");
        assert_eq!(s.decisions["goals::Decision:g:d15"].status,"skipped", "a skipped parent skips its child");
        assert_eq!(s.goals["g"].status,"open");
    }

    #[test]
    fn a_planner_decision_escalates_to_memo_and_an_escalated_decision_reports() {
        let (_p, mut s) = open();
        let plan = json!({"text":"ship","plan":{
            "decisions":[
                {"key":"d_memo","question":"deploy?","options":["yes","no"],"decider":"memo","blocks":["t_memo"]},
                {"key":"d_user","question":"which color?","options":["red","blue"],"decider":"user","blocks":["t_user"]}
            ],
            "tasks":[
                {"key":"t_memo","text":"deploy"},
                {"key":"t_user","text":"paint"}
            ]
        }});
        s.apply("goals::Goal:g","create",&plan).unwrap();
        let dm="goals::Decision:g:d_memo";
        let du="goals::Decision:g:d_user";
        assert_eq!(s.decisions[dm].status,"escalated");
        assert_eq!(s.decisions[du].status,"waiting_user");
        let report = s.report_due("g", now()).expect("an escalated decision is reported to Memo");
        assert!(report.contains("deploy?") && report.contains("yes"), "{report}");
        let asks = s.ask_notices(now()).unwrap();
        assert!(asks.iter().any(|(_, t)| t.contains("which color?")), "{asks:?}");
        assert!(s.ask_notices(now()).unwrap().is_empty(), "the user is asked once");
        s.apply(dm,"answer",&json!({"choice":"yes","rationale":"approved","by":"memo"})).unwrap();
        assert_eq!(s.decisions[dm].status,"decided");
        assert_eq!(s.decisions[dm].decided_by.as_deref(), Some("memo"));
        assert_eq!(s.tasks["goals::Task:g:t_memo"].status,"owed");
        s.apply(du,"answer",&json!("red")).unwrap();
        assert_eq!(s.decisions[du].status,"decided");
        assert_eq!(s.decisions[du].decided_by.as_deref(), Some("user"));
        assert_eq!(s.tasks["goals::Task:g:t_user"].status,"owed");
    }

    #[test]
    fn an_open_decision_is_published_as_an_issue_with_one_button_per_option() {
        // the page flags a peer that has an issue and opens its panel over the chat; a question waiting for the person had none, so "Waiting for you" showed a card with no flag (2026-12-16)
        let (p, mut s) = open();
        s.apply("goals::Goal:g", "create", &json!({"text": "ship it", "plan": {
            "decisions": [{"key": "petri_state", "name": "petri_state", "question": "Where does petri stand?", "options": ["working", "needs-install", "blocked"]}],
            "tasks": []
        }})).unwrap();
        let d = "goals::Decision:g:petri_state";
        assert_eq!(s.decisions[d].status, "open", "an undecided question with no decider is open");
        let rows = s.rows();
        let i = rows.get("goals::Issue:g:petri_state").expect("an open decision has an issue");
        assert_eq!(i["peer"], "goals");
        assert!(i["title"].as_str().unwrap().contains("petri_state"), "{:?}", i["title"]);
        assert!(i["text"].as_str().unwrap().contains("Where does petri stand?"), "the question is said: {:?}", i["text"]);
        let acts = i["actions"].as_array().unwrap();
        assert_eq!(acts.len(), 3, "one button per option: {acts:?}");
        assert_eq!(acts[0]["label"], "working");
        assert_eq!(acts[1]["decide"], json!({"card": d, "value": "needs-install"}), "a button is the person's answer, through the decision door");
        assert!(acts.iter().all(|a| a["write"].is_null()), "a decision is answered through `decide`, not a write");
        assert_eq!(s.goal_state()["issues"].as_array().unwrap().len(), 1, "the compact state the page reads carries it");
        s.apply(d, "answer", &json!("working")).unwrap();
        assert!(s.goal_state()["issues"].as_array().unwrap().is_empty(), "answered: no issue");
        assert!(s.rows().get("goals::Issue:g:petri_state").is_none(), "it goes when the question is answered");
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn a_recorded_decision_is_kept_for_future_planner_passes_in_the_project() {
        let (_p, mut s) = open();
        s.apply("goals::Project:p","create",&json!({"name":"Membrane","text":"repo"})).unwrap();
        s.apply("goals::Goal:g","create",&json!({"text":"first","project":"p","plan":{
            "decisions":[{"key":"d1","question":"which db?","options":["sqlite","pg"],"decider":"planner","remember":true}],
            "tasks":[]
        }})).unwrap();
        s.apply_planner_decisions("g", &json!([{"key":"d1","choice":"sqlite","rationale":"small and local"}])).unwrap();
        assert!(s.decisions["goals::Decision:g:d1"].remember);
        s.apply("goals::Goal:g2","create",&json!({"text":"second","project":"p","plan":{"tasks":[],"decisions":[]}})).unwrap();
        let text = s.planner_text("g2");
        assert!(text.contains("Recorded decisions") && text.contains("which db?") && text.contains("sqlite"), "{text}");
    }

    #[test]
    fn projects_group_goals_tasks_and_decisions_and_show_in_goal_state() {
        let (_p, mut s) = open();
        s.apply("goals::Project:p","create",&json!({"name":"Membrane","text":"the repo"})).unwrap();
        s.apply("goals::Project:p","text",&json!("the repo, updated")).unwrap();
        s.apply("goals::Goal:g","create",&json!({"text":"work","project":"p","plan":{
            "decisions":[{"key":"d1","question":"which?","options":["a","b"],"decider":"planner"}],
            "tasks":[{"key":"t1","text":"do it"}]
        }})).unwrap();
        let rows = s.rows();
        let pr = rows.get("goals::Project:p").expect("the project row exists");
        assert_eq!(pr["name"], json!("Membrane"));
        assert_eq!(pr["text"], json!("the repo, updated"));
        assert_eq!(pr["goals"], json!(["g"]));
        assert_eq!(pr["tasks"], json!(["goals::Task:g:t1"]));
        assert_eq!(pr["decisions"], json!(["goals::Decision:g:d1"]));
        assert_eq!(rows["goals::Goal:g"]["project"], json!("p"));
        assert_eq!(rows["goals::Task:g:t1"]["project"], json!("p"));
        assert_eq!(rows["goals::Decision:g:d1"]["project"], json!("p"));
        let st = s.goal_state();
        let projects = st["projects"].as_array().expect("goal state has projects");
        let p = projects.iter().find(|x| x["id"] == json!("p")).expect("project p in goal state");
        assert_eq!(p["goals"], json!(["g"]));
        assert_eq!(p["tasks"], json!(["goals::Task:g:t1"]));
        assert_eq!(p["decisions"], json!(["goals::Decision:g:d1"]));
        let ds = st["decisions"].as_array().expect("goal state has decisions");
        assert_eq!(ds[0]["id"], json!("goals::Decision:g:d1"));
        assert!(st["directory"]["tasks"].as_array().unwrap().contains(&json!("goals::Task:g:t1")));
        assert!(st["directory"]["decisions"].as_array().unwrap().contains(&json!("goals::Decision:g:d1")));
        assert_eq!(ds[0]["project"], json!("p"));
        assert_eq!(ds[0]["question"], json!("which?"));
    }

    #[test]
    fn a_worker_can_escalate_a_decision_to_the_planner() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g","create",&json!({"text":"x","plan":{"tasks":[{"key":"a","text":"a"}]}})).unwrap();
        let e=s.pump(1).unwrap().unwrap();
        s.worker_reply(&e,"ESCALATE should we use the local or remote db?",None).unwrap();
        assert_eq!(s.tasks[&e].status,"stuck");
        assert!(s.tasks[&e].receipt.as_deref().unwrap().contains("local or remote db"));
        assert!(s.goals["g"].replan.as_deref().unwrap().contains("stuck"));
        assert!(s.planner_text("g").contains("local or remote db"), "the planner sees the worker escalation");
    }


    #[test]
    fn an_old_state_without_projects_or_new_decision_fields_still_loads() {
        let p = tmp();
        std::fs::write(&p, r#"{"goals":{"g":{"text":"x","status":"open","parked":false,"plan_calls":0,"at":1.0}},"tasks":{},"waits":{},"decisions":{"goals::Decision:g:d":{"goal":"g","key":"d","name":"d","summary":"old","status":"open","deps":[],"blocks":[]}},"results":{}}"#).unwrap();
        let s = State::open(&p).unwrap();
        assert_eq!(s.goals["g"].project, "main");
        assert!(s.projects.contains_key("main"));
        assert_eq!(s.decisions["goals::Decision:g:d"].decider, "user");
        assert_eq!(s.decisions["goals::Decision:g:d"].question, "");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_created_goal_with_a_planner_decision_keeps_its_planner_reason() {
        let (_p, mut s) = open();
        s.apply("goals::Goal:g","create",&json!({"text":"x","plan":{"tasks":[],"decisions":[{"key":"d","question":"which?","options":["a"],"decider":"planner"}]}})).unwrap();
        assert!(s.goals["g"].replan.as_deref().unwrap_or("").contains("decision"), "{:?}", s.goals["g"].replan);
    }

}
