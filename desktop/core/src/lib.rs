//! Window-independent inventory, policy and persistence.
#![cfg(windows)]
pub mod client;
pub mod coordinator;
pub mod delegation;
pub mod discovery;
pub mod distribution;
pub mod explanation;
mod file_checks;
mod listing;
pub mod migration;
pub mod names;
mod model_http;
pub mod model_settings;
pub mod models;
pub mod monitor;
pub mod overview;
pub mod meter;
pub mod processes;
mod refresh;
pub mod reports;
pub mod resident;
pub mod review;
mod scan;
pub mod service;
mod store;
pub mod tools;
mod unique;
pub mod update;
pub mod worktrees;
pub use scan::skill_roots;
pub use scan::{agent_usage, Grant, Image, scan, scan_measured, scan_reconciled};
pub use scan::{duplicates, cache, cleanup, edits, mft, observer, projects, saved};
pub use store::{
    InventoryCleanup, recover_for_startup,
    combined, Folder, Item, SpaceEntry, Summary, folders, history, history_page, scoped_page, model_page, page, recover,
    selected_page, space_page, space_query, map_file, directory_changes, growing_files,
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
