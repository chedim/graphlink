//! graphlink-face: the face kernel. Slice 1 of docs/face-renderer.md (membrane): the baby, flat and turned.
mod frame;
mod head;
mod params;
mod face;
mod math;
pub use face::FaceR;
pub use frame::{Cell, Frame, Pose};
pub use head::Head3D;
pub use params::Params;
