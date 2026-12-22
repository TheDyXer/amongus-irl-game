//! Camera phones: one relay per phone, one frame buffer per slot (docs/CONTRACT.md §6).

pub mod buffer;
pub mod discovery;
pub mod droidcam;
pub mod manager;
pub mod mjpeg;
pub mod relay;
pub mod signal;
pub mod torch;
