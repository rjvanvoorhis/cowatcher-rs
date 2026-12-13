//! Client-side use cases and the ports they need.
//!
//! One [`session::ClientSession`] per joined room, driven by one input enum.

pub mod ports;
pub mod session;
