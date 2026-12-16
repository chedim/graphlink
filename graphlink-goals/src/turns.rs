//! The turn runner: planner and worker turns run on a background thread over the shared goal state. The serve loop keeps
//! polling the peer and publishing while a model or door call is in flight, so forwarded `goals::` reads are answered
//! during a turn. Claiming a turn is atomic; the state lock is released before the model call and re-taken only to commit.
use crate::model::{planner_turn, worker_turn, Provider, ToolBroker};
use crate::state::{State, NS};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

pub struct Runner {
    pub provider: Provider,
    pub broker: Option<Arc<ToolBroker>>,
    pub pool: u32,
}

enum Work {
    Planner { goal: String, prompt: String },
    Worker { task: String, prompt: String },
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

impl Runner {
    /// Start the background turn thread. One turn at a time; the loop stops when the process does (or `stop` is set).
    pub fn spawn(self, state: Arc<Mutex<State>>, stop: Arc<AtomicBool>) {
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                // A turn is one model/door call in a long-lived thread: a panic in one task must not kill the
                // runner and leave every owed task unserved (the goal peer would then look idle for ever).
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let work = match self.claim(&state, now()) {
                        Ok(w) => w,
                        Err(e) => { eprintln!("graphlink-goals: turn selection: {e}"); None }
                    };
                    match work {
                        Some(Work::Planner { goal, prompt }) => self.run_planner(&state, goal, prompt),
                        Some(Work::Worker { task, prompt }) => self.run_worker(&state, task, prompt),
                        None => thread::sleep(Duration::from_millis(200)),
                    }
                }));
                if outcome.is_err() {
                    eprintln!("graphlink-goals: a turn panicked; the runner stays up and retries");
                    thread::sleep(Duration::from_millis(1000));
                }
            }
        });
    }

    /// Claim one turn under the state lock: a pending planner reason first, then a worker task.
    fn claim(&self, state: &Arc<Mutex<State>>, now: f64) -> Result<Option<Work>, String> {
        let mut st = lock(state);
        if let Some((goal, prompt)) = st.begin_plan(now)? {
            return Ok(Some(Work::Planner { goal, prompt }));
        }
        if self.broker.is_some() {
            if let Some(task) = st.pump(self.pool)? {
                let prompt = st.worker_text(&task)?;
                return Ok(Some(Work::Worker { task, prompt }));
            }
        }
        let owed = st.tasks.values().filter(|t| t.status == "owed").count();
        if owed > 0 {
            let busy = st.tasks.values().filter(|t| t.status == "running").count();
            eprintln!("graphlink-goals: {owed} owed task(s), {busy} running, pool {}: pump took none", self.pool);
        }
        Ok(None)
    }

    fn run_planner(&self, state: &Arc<Mutex<State>>, goal: String, prompt: String) {
        let outcome = planner_turn(&self.provider, &prompt);
        let mut st = lock(state);
        match outcome {
            Ok(reply) => {
                if let Some(plan) = reply.plan {
                    let id = format!("{NS}::Goal:{goal}");
                    if let Err(e) = st.apply(&id, "plan", &plan) {
                        let _ = st.remember_plan_error(&goal, &e);
                        let _ = st.planner_reply(&goal, &format!("UNCHANGED the plan was refused: {e}"));
                        return;
                    }
                }
                if let Some(decisions) = reply.decisions {
                    if let Err(e) = st.apply_planner_decisions(&goal, &decisions) {
                        let _ = st.remember_plan_error(&goal, &e);
                        let _ = st.planner_reply(&goal, &format!("UNCHANGED decisions refused: {e}"));
                        return;
                    }
                }
                if let Some(escalate) = reply.escalate {
                    if let Err(e) = st.apply_planner_escalations(&goal, &escalate) {
                        let _ = st.remember_plan_error(&goal, &e);
                        let _ = st.planner_reply(&goal, &format!("UNCHANGED escalation refused: {e}"));
                        return;
                    }
                }
                if let Err(e) = st.planner_reply(&goal, &reply.verdict) { eprintln!("graphlink-goals: planner {goal}: {e}"); }
            }
            Err(e) => {
                eprintln!("graphlink-goals: planner for {goal}: {e}");
                let _ = st.planner_reply(&goal, &format!("UNCHANGED the planner call failed: {e}"));
            }
        }
    }

    fn run_worker(&self, state: &Arc<Mutex<State>>, task: String, prompt: String) {
        let Some(broker) = &self.broker else { return };
        let text = match worker_turn(&self.provider, broker, &prompt) {
            Ok(t) => t,
            Err(e) => { eprintln!("graphlink-goals: worker {task}: {e}"); call_failed_text(&e) }
        };
        let mut st = lock(state);
        if let Err(e) = st.worker_reply(&task, &text, None) { eprintln!("graphlink-goals: worker {task}: {e}"); }
    }
}

/// What a worker call that failed (the endpoint, the network) says to the task: no verdict, so the task is put back and tried again by itself, with this as what its last step said.
pub fn call_failed_text(e: &str) -> String { format!("the model call failed ({e}); trying again") }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn tmp() -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("goals-turns-{}-{}-{}", std::process::id(), n, now()))
    }

    #[test]
    fn a_failed_model_call_puts_the_task_back_instead_of_marking_it_stuck() {
        let text = call_failed_text("the model endpoint answered HTTP 500: busy");
        for verdict in ["DONE", "FAILED", "STUCK", "ESCALATE", "SPLIT"] { assert!(!text.starts_with(verdict), "no verdict: {text}"); }
        let p = tmp();
        let mut s = State::open(&p).unwrap();
        s.apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        let e = s.pump(1).unwrap().unwrap();
        s.worker_reply(&e, &text, None).unwrap();
        assert_eq!(s.tasks[&e].status, "owed", "it is tried again by itself");
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn claiming_a_worker_turn_releases_the_state_lock() {
        let p = tmp();
        let state = Arc::new(Mutex::new(State::open(&p).unwrap()));
        lock(&state).apply("goals::Goal:g", "create", &json!({"text": "x"})).unwrap();
        let runner = Runner {
            provider: Provider { curl_bin: "curl".into(), base_url: "http://127.0.0.1:1".into(), model: "m".into(), key: None, reasoning: None, connector: None },
            broker: Some(Arc::new(ToolBroker::new())),
            pool: 1,
        };
        let work = runner.claim(&state, 1.0).unwrap().expect("the default plan task is owed");
        match work {
            Work::Worker { task, .. } => assert_eq!(task, "goals::Task:g:plan"),
            _ => panic!("expected a worker turn"),
        }
        assert!(state.try_lock().is_ok(), "the claim does not hold the state lock");
        let _ = std::fs::remove_file(&p);
    }
}
