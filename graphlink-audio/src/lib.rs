//! graphlink-audio: an audio/mic router as a graph on a GraphLink seat (docs/audio-router.md).
//! `<ns>::Device:<name>` mirrors the sound server's sources and sinks, `<ns>::Virtual:<name>` makes a virtual speaker or microphone, `<ns>::Route:<key>` joins a source to a sink.
//! The server is behind the `sound::Sound` trait (the real one is `pactl`), so the entity and route logic is tested with a fake.
pub mod bridge;
pub mod cli;
pub mod peer;
pub mod serve;
pub mod sound;
