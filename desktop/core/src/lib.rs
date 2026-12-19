//! Window-independent inventory, policy and persistence.
#![cfg(windows)]
pub mod client;
pub mod coordinator;
pub mod delegation;
pub mod distribution;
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
pub mod update;
pub use scan::cleanup;
pub use scan::{Grant, Image, scan, scan_measured, scan_reconciled};
pub use store::{
    Folder, Item, SpaceEntry, Summary, folders, history, model_page, page, recover, selected_page,
    space_page,
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
