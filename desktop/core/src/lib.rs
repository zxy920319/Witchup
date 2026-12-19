//! Window-independent inventory, policy and persistence.
#![cfg(windows)]
mod listing;
mod scan;
mod store;
pub use scan::{Grant, Image, scan};
pub use store::{Item, Summary, history, page, recover};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
