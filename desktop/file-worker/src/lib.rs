//! The host starts only its pinned companion. No ambient-token fallback.
#![cfg(windows)]
mod sandbox;
#[cfg(feature = "runtime-probe")]
pub use sandbox::RuntimeProbe;
pub use sandbox::{Launch, Worker};
mod protocol;
pub use protocol::{MAGIC, Request, Response, serve};
