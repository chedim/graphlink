//! Which browser: the host's. `--chrome <path>`, else the `CHROME` environment variable, else the usual names on PATH, else (macOS) the application. Nothing is downloaded.
use std::path::{Path, PathBuf};

const NAMES: [&str; 6] = ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "chrome", "chrome-browser"];
const APPS: [&str; 2] = ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium"];

/// The browser binary to launch, or why there is none (said in words, for the `error` of a Page).
pub fn find(configured: Option<&str>) -> Result<String, String> {
    if let Some(p) = configured { return if Path::new(p).is_file() { Ok(p.to_string()) } else { Err(format!("no browser at --chrome {p}: the file does not exist")) }; }
    if let Ok(p) = std::env::var("CHROME") { if !p.is_empty() { return if Path::new(&p).is_file() { Ok(p) } else { Err(format!("no browser at CHROME={p}: the file does not exist")) }; } }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) { for n in NAMES { let c: PathBuf = dir.join(n); if c.is_file() { return Ok(c.to_string_lossy().into_owned()); } } }
    }
    if let Some(app) = APPS.iter().find(|a| Path::new(a).is_file()) { return Ok(app.to_string()); }
    Err("no browser found: install Chrome or Chromium, or give its path with --chrome or the CHROME environment variable (this peer downloads none)".into())
}
