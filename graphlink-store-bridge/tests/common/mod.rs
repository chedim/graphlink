//! The seat as the tests play it: the shared v2 fake seat (graphlink_shm::testing) with this peer's namespace.
#![allow(dead_code)]
use graphlink_store_bridge::peer::Peer;
pub use graphlink_shm::testing::{cell, Reader, PARAMS, V2ARGS};

pub const NS: &str = "lib";

pub struct FakeSeat(pub graphlink_shm::testing::FakeSeat);
impl std::ops::Deref for FakeSeat { type Target = graphlink_shm::testing::FakeSeat; fn deref(&self) -> &Self::Target { &self.0 } }
impl std::ops::DerefMut for FakeSeat { fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 } }
impl FakeSeat {
    pub fn start(tag: &str) -> FakeSeat { FakeSeat(graphlink_shm::testing::FakeSeat::start("sb", tag)) }
    pub fn peer(&self) -> Peer { self.0.peer(NS) }
}
