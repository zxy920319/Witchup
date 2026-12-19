//! Window-independent inventory, policy and persistence.
#![cfg(windows)]
pub mod coordinator;
pub mod delegation;
pub mod explanation;
mod listing;
pub mod migration;
mod model_http;
pub mod model_settings;
pub mod models;
pub mod monitor;
mod refresh;
pub mod review;
mod scan;
mod store;
pub mod tools;
pub mod transfer;
mod unique;
pub use scan::{Grant, Image, scan, scan_measured, scan_reconciled};
pub use store::{Item, SpaceEntry, Summary, history, model_page, page, recover, space_page};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
