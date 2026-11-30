//! SQLite storage for the whole app.
//!
//! One file holds everything. Migrations live in `migrations/` and run on
//! open. Queries use runtime binding for now; switch hot paths to the
//! compile time checked `query!` macros once the schema settles.

mod audit;
mod business;
mod db;
mod documents;
mod drafts;
mod import;
mod index;
mod jobs;
mod mail;
mod pop3;
mod settings;

pub use audit::{Actor, AuditEntry};
pub use business::{
    domain_of, BusinessCounts, CustomerRow, ProductQuery, ProductRow, StockMovement, FREE_MAIL,
};
pub use db::Db;
pub use documents::{DocSummary, DocVersion, Document, Logo};
pub use drafts::{DraftContent, NewDraft, Question, ReplyDraft, ReplyHeaders, ReviewCounts};
pub use import::{ImportReport, SheetRecords};
pub use index::{
    decode_vector, encode_vector, ChunkHit, DocumentInfo, IndexRoot, KnownDocument, NewChunk,
    NewDocument,
};
pub use jobs::{Job, JobHandler, JobQueue, JobStatus, Worker};
pub use mail::{
    Digest, DigestItem, Flags, FolderState, MailCounts, MailView, MessageDetail, MessageQuery,
    MessageSummary, NewMessage, Triage,
};

/// Current time as Unix milliseconds. All stored times use this unit.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn db_err(e: sqlx::Error) -> ps_core::Error {
    ps_core::Error::Database(e.to_string())
}

/// Escapes `%`, `_` and `\` for a LIKE pattern that uses `ESCAPE '\'`.
pub(crate) fn like_pattern(s: &str) -> String {
    let mut out = String::from("%");
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// Turns free text into a safe FTS5 query: each word becomes a quoted
/// prefix term, joined with OR, so no FTS syntax from the user (or from an
/// email) reaches the engine. `None` when there are no words.
pub fn fts_query(text: &str) -> Option<String> {
    let terms: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(24)
        .map(|w| format!("\"{}\"*", w.to_lowercase()))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

#[cfg(test)]
mod tests {
    #[test]
    fn fts_query_is_safe() {
        assert_eq!(
            super::fts_query("M8 bolt, \"40mm\" NEAR(x)").as_deref(),
            Some("\"m8\"* OR \"bolt\"* OR \"40mm\"* OR \"near\"* OR \"x\"*")
        );
        assert_eq!(super::fts_query(" -- "), None);
    }
}
