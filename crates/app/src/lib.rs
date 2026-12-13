//! Use cases and port traits. Orchestration only: domain rules live in
//! `domain`, technology lives in adapters.
//!
//! `server` and `client` hold the two sides; `testing` holds in-memory
//! implementations of the ports (used by tests, and by `bin-server` for its
//! ephemeral room store).

pub mod client;
pub mod server;
pub mod testing;
