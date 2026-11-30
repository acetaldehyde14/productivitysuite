//! Types for AI reply drafts and the lookups behind them.
//!
//! A lookup answers "what do we charge for this" or "what do we say about
//! that" from the user's own data, in a fixed order: the product list
//! (priced in Rust), then answers the user gave before, then indexed
//! files. Files only give hints. When nothing settles it, the user gets a
//! question, and the draft keeps a marked gap until they answer.

use serde::{Deserialize, Serialize};
use specta::Type;

/// What a lookup is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LookupKind {
    /// The price of an item the sender named.
    Price,
    /// Any other fact the reply needs, such as a lead time.
    Info,
}

/// A product from the database with its price worked out in Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProductFact {
    pub product_id: String,
    pub sku: String,
    pub name: String,
    pub unit: String,
    #[specta(type = f64)]
    pub qty: i64,
    #[specta(type = f64)]
    pub unit_price_cents: i64,
    #[specta(type = f64)]
    pub line_total_cents: i64,
    /// Which price rule applied, in plain words.
    pub explanation: String,
    /// On hand less reserved, over all locations.
    #[specta(type = f64)]
    pub available: i64,
    pub lead_time_days: u32,
}

/// Something the user told the app before, in answer to a question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AnswerFact {
    pub question_id: String,
    pub question: String,
    pub answer: String,
    #[specta(type = f64)]
    pub answered_at: i64,
}

/// A passage from an indexed file that may hold the answer. Shown to the
/// user, never used as a price on its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileHint {
    pub document_id: String,
    pub name: String,
    pub snippet: String,
}

/// The result of looking one thing up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Lookup {
    pub kind: LookupKind,
    /// What was looked up, in the sender's words.
    pub item: String,
    #[specta(type = f64)]
    pub qty: i64,
    pub product: Option<ProductFact>,
    pub answer: Option<AnswerFact>,
    pub files: Vec<FileHint>,
    /// Set when the app had to ask the user.
    pub question_id: Option<String>,
}

impl Lookup {
    /// True when the lookup settled the matter without the user.
    pub fn found(&self) -> bool {
        self.product.is_some() || self.answer.is_some()
    }
}

/// Where a reply draft is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DraftStatus {
    /// Written by the AI or edited by the user. Not yet approved.
    Draft,
    /// The user approved this exact content. Any edit sends it back to draft.
    Approved,
    /// A send started and has not finished.
    Sending,
    Sent,
    Discarded,
}

impl DraftStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Approved => "approved",
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Discarded => "discarded",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "approved" => Self::Approved,
            "sending" => Self::Sending,
            "sent" => Self::Sent,
            "discarded" => Self::Discarded,
            _ => Self::Draft,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum QuestionStatus {
    Open,
    Answered,
    Dismissed,
}

impl QuestionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Answered => "answered",
            Self::Dismissed => "dismissed",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "answered" => Self::Answered,
            "dismissed" => Self::Dismissed,
            _ => Self::Open,
        }
    }
}

/// Opens a gap the user must fill in a draft, such as `[[price for pumps]]`.
pub const GAP_OPEN: &str = "[[";
pub const GAP_CLOSE: &str = "]]";

/// True when a draft still has a gap marked for the user to fill.
pub fn has_gaps(body: &str) -> bool {
    body.find(GAP_OPEN)
        .is_some_and(|i| body[i + GAP_OPEN.len()..].contains(GAP_CLOSE))
}

/// The form a topic is compared in: lower case, words only, single spaces.
/// "  Pump-200, blue " and "pump 200 blue" become the same.
pub fn normalize_topic(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_gaps() {
        assert!(has_gaps("Price is [[price for pumps]] each."));
        assert!(!has_gaps("Price is S$10.00 each."));
        assert!(!has_gaps("Odd [[ bracket"));
        assert!(!has_gaps("Odd ]] then [["));
    }

    #[test]
    fn normalizes_topics() {
        assert_eq!(normalize_topic("  Pump-200, Blue "), "pump 200 blue");
        assert_eq!(normalize_topic("--"), "");
    }

    #[test]
    fn statuses_round_trip() {
        for s in [
            DraftStatus::Draft,
            DraftStatus::Approved,
            DraftStatus::Sending,
            DraftStatus::Sent,
            DraftStatus::Discarded,
        ] {
            assert_eq!(DraftStatus::parse(s.as_str()), s);
        }
        for s in [
            QuestionStatus::Open,
            QuestionStatus::Answered,
            QuestionStatus::Dismissed,
        ] {
            assert_eq!(QuestionStatus::parse(s.as_str()), s);
        }
    }
}
