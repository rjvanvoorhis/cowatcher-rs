//! The Cowatcher client's composition-root library: start-up, the event
//! loop, the clock, the build-time defaults, and the window's remembered
//! connection settings. Shared by the
//! `cowatcher-client` (terminal) binary and, from plan 020, the `cowatcher`
//! (window) binary.

pub mod clock;
pub mod event_loop;
pub mod settings;
pub mod start;
pub mod window;
