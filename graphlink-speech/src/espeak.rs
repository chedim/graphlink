//! The phonemes of a clause by `espeak-ng`, run as a separate process (it is GPL: it is never linked).
use std::process::{Command, Stdio};

/// The IPA phonemes of `text` in the espeak voice `voice` (`en-us`). `program` is the owner's `--espeak`.
pub fn phonemes(program: &str, voice: &str, text: &str) -> Result<String, String> {
    let out = Command::new(program).args(["-q", "--ipa", "-v", voice, "--", text]).stdin(Stdio::null()).output().map_err(|e| format!("cannot run {program}: {e}"))?;
    if !out.status.success() { return Err(format!("{program} failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim())); }
    let s = String::from_utf8_lossy(&out.stdout);
    Ok(s.split_whitespace().collect::<Vec<_>>().join(" "))
}
