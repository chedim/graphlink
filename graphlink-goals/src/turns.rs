//! The turn runner: one planner or worker turn per step, in the peer. The loop calls `step` after the state beat and
//! before the next publish; the model answer lands back in the same `State`, which is the source the seat reads.
use crate::model::{planner_turn, worker_turn, Door, Provider};
use crate::state::{State, NS};

pub struct Runner {
    pub provider: Provider,
    pub door: Option<Door>,
    pub pool: u32,
    pub max_rounds: u32,
}

impl Runner {
    /// One turn if one is due: a pending planner reason first, then a worker task while a pool slot is free.
    pub fn step(&self, state: &mut State, now: f64) -> Result<(), String> {
        if let Some((goal, prompt)) = state.begin_plan(now)? {
            let outcome = planner_turn(&self.provider, &prompt);
            match outcome {
                Ok((plan, verdict)) => {
                    if let Some(plan) = plan {
                        let id = format!("{NS}::Goal:{goal}");
                        if let Err(e) = state.apply(&id, "plan", &plan) {
                            state.remember_plan_error(&goal, &e)?;
                            state.planner_reply(&goal, &format!("UNCHANGED the plan was refused: {e}"))?;
                            return Ok(());
                        }
                    }
                    state.planner_reply(&goal, &verdict)?;
                }
                Err(e) => {
                    eprintln!("graphlink-goals: planner for {goal}: {e}");
                    state.planner_reply(&goal, &format!("UNCHANGED the planner call failed: {e}"))?;
                }
            }
            return Ok(());
        }
        if let Some(door) = &self.door {
            if let Some(task) = state.pump(self.pool)? {
                let prompt = state.worker_text(&task)?;
                let text = match worker_turn(&self.provider, door, &prompt, self.max_rounds) {
                    Ok(t) => t,
                    Err(e) => { eprintln!("graphlink-goals: worker {task}: {e}"); format!("STUCK the worker call failed: {e}") }
                };
                state.worker_reply(&task, &text, None)?;
            }
        }
        Ok(())
    }
}
