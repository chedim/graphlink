//! The seat as the tests play it: the shared v2 fake seat (graphlink_shm::testing) with this peer's namespace. The peer starts on its own thread, so a write waits for the link to open.
#![allow(dead_code)]
pub use graphlink_shm::testing::{cell, Reader, PARAMS};
use serde_json::Value as J;

pub const NS: &str = "jira";

pub struct FakeSeat(pub graphlink_shm::testing::FakeSeat);
impl std::ops::Deref for FakeSeat { type Target = graphlink_shm::testing::FakeSeat; fn deref(&self) -> &Self::Target { &self.0 } }
impl std::ops::DerefMut for FakeSeat { fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 } }
impl FakeSeat {
    pub fn start(tag: &str) -> FakeSeat { FakeSeat(graphlink_shm::testing::FakeSeat::start("sb", tag)) }
    /// the seat sends a write for a node of the peer's namespace; the peer's hello may not be in yet, so this pumps until the link is open
    pub fn write(&mut self, wid: &str, id: &str, prop: &str, value: J) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
        self.0.pump();
        while !self.0.link.is_open() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(10));
            self.0.pump();
        }
        self.0.write(wid, id, prop, value);
    }
}
