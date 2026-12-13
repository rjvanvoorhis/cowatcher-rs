//! The domain model: rooms, members, playback state, sync math, and chat.
//!
//! Pure and shared by server and client. No I/O, no async, no serde, no clock
//! reads, no id or random generation. See `docs/architecture.md`.

pub mod chat;
pub mod clock;
pub mod drift;
pub mod echo;
pub mod ids;
pub mod markup;
pub mod media;
pub mod member;
pub mod pending;
pub mod playback;
pub mod room;
pub mod time;
pub mod view;
