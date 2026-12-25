//! The OS backends: `hostname` (for the default namespace) and `sources` (one per kind of thing the host exposes).
#[cfg(any(test, not(target_os = "macos")))]
mod procfs;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
mod other;

#[cfg(target_os = "macos")]
pub use macos::{hostname, sources};
#[cfg(not(target_os = "macos"))]
pub use other::{hostname, sources};
