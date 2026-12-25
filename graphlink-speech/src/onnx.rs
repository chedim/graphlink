//! The one ONNX runtime environment of the process (the runtime allows one): the engines share it.
pub fn env() -> Result<ort::environment::Environment, String> {
    static ENV: std::sync::Mutex<Option<ort::environment::Environment>> = std::sync::Mutex::new(None);
    let mut held = ENV.lock().map_err(|_| "onnx runtime: the environment is poisoned".to_string())?;
    if let Some(e) = held.as_ref() { return Ok(e.clone()); }
    let e = ort::init().build().map_err(|e| format!("onnx runtime: {e}"))?;
    *held = Some(e.clone());
    Ok(e)
}

pub fn err<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ { move |e| format!("{what}: {e}") }
