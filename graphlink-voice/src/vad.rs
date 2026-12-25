//! Voice activity: Silero VAD (an ONNX file) on windows of 512 samples at 16 kHz. It carries a state and the last 64 samples of the window before.
use crate::segment::WINDOW;
use ort::session::Session;
use ort::value::Tensor;

const CONTEXT: usize = 64;

/// The one ONNX runtime environment of the process (the runtime allows one): the voice activity model and the speaker model share it.
pub fn env() -> Result<ort::environment::Environment, String> {
    static ENV: std::sync::Mutex<Option<ort::environment::Environment>> = std::sync::Mutex::new(None);
    let mut held = ENV.lock().map_err(|_| "onnx runtime: the environment is poisoned".to_string())?;
    if let Some(e) = held.as_ref() { return Ok(e.clone()); }
    let e = ort::init().build().map_err(|e| format!("onnx runtime: {e}"))?;
    *held = Some(e.clone());
    Ok(e)
}

pub struct Vad { _env: ort::environment::Environment, session: Session, state: Vec<f32>, context: Vec<f32> }

fn err<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ { move |e| format!("{what}: {e}") }

impl Vad {
    pub fn load(path: &str) -> Result<Vad, String> {
        let env = env()?;
        let session = Session::builder(&env).map_err(err("onnx runtime"))?.with_intra_threads(1).map_err(err("onnx runtime"))?.commit_from_file(path).map_err(err(&format!("cannot load {path}")))?;
        Ok(Vad { _env: env, session, state: vec![0.0; 2 * 128], context: vec![0.0; CONTEXT] })
    }

    /// Forgets the state: the next window is the first of a new stream (the microphone was muted).
    pub fn reset(&mut self) { self.state = vec![0.0; 2 * 128]; self.context = vec![0.0; CONTEXT]; }

    /// The probability that a window of 512 samples (mono, 16 kHz, -1 to 1) is speech.
    pub fn prob(&mut self, window: &[f32]) -> Result<f32, String> {
        debug_assert_eq!(window.len(), WINDOW);
        let mut input = self.context.clone();
        input.extend_from_slice(window);
        let n = input.len() as i64;
        let outputs = self.session.run(ort::inputs![
            "input" => Tensor::from_array(([1i64, n], input)).map_err(err("input"))?,
            "state" => Tensor::from_array(([2i64, 1, 128], self.state.clone())).map_err(err("state"))?,
            "sr" => Tensor::from_array(([1i64], vec![16000i64])).map_err(err("sr"))?,
        ]).map_err(err("the voice activity model"))?;
        let (_, p) = outputs["output"].try_extract_tensor::<f32>().map_err(err("output"))?;
        let prob = *p.first().ok_or("the model gave no probability")?;
        let (_, s) = outputs["stateN"].try_extract_tensor::<f32>().map_err(err("stateN"))?;
        self.state = s.to_vec();
        self.context = window[WINDOW - CONTEXT..].to_vec();
        Ok(prob)
    }
}
