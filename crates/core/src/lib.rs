//! Shared types used by every crate in the workspace.
//!
//! This crate has no I/O. It holds the app's settings model, the on disk
//! layout, and the common error type, so the other crates and the Tauri
//! shell agree on one set of types.

pub mod error;
pub mod paths;
pub mod settings;

pub use error::{Error, Result};
pub use paths::AppPaths;
pub use settings::{GstSettings, Settings};
