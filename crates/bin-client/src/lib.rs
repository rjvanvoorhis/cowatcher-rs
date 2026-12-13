//! The Cowatcher client's composition-root library: start-up, the event
//! loop, the clock, and the build-time defaults. Shared by the
//! `cowatcher-client` (terminal) binary and, from plan 020, the `cowatcher`
//! (window) binary.

pub mod clock;
pub mod event_loop;
pub mod start;
pub mod window;
