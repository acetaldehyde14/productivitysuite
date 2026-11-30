//! Shared types used by every crate in the workspace.
//!
//! This crate has no I/O. It holds the app's settings model, the on disk
//! layout, and the common error type, so the other crates and the Tauri
//! shell agree on one set of types.

pub mod ai;
pub mod business;
pub mod docs;
pub mod error;
pub mod import;
pub mod mail;
pub mod money;
pub mod paths;
pub mod pricing;
pub mod reply;
pub mod rules;
pub mod settings;

pub use ai::{AiProvider, AiSettings};
pub use business::{Customer, PriceRule, PriceTier, Product, StockLevel};
pub use docs::{DocData, DocKind, DocLine, EditOp, InfoRow, Party, Totals};
pub use error::{Error, Result};
pub use mail::{Address, AttachmentInfo, Category, MailAccount, Protocol, Security};
pub use paths::AppPaths;
pub use reply::{
    AnswerFact, DraftStatus, FileHint, Lookup, LookupKind, ProductFact, QuestionStatus,
};
pub use rules::{default_ignore_rules, IgnoreRule, IgnoreRules};
pub use settings::{GstSettings, MailSettings, Settings};
