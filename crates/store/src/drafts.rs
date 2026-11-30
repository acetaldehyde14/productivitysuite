//! Reply drafts and the questions the app asks the user.
//!
//! The AI creates drafts with status `draft` and nothing else. Only user
//! commands approve, edit, send or discard. Approval stores a hash of the
//! exact content, and [`Db::claim_for_send`] refuses a draft whose content
//! no longer matches it.

use ps_core::reply::{has_gaps, normalize_topic};
use ps_core::{Address, DraftStatus, Error, FileHint, Lookup, LookupKind, QuestionStatus, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use specta::Type;
use uuid::Uuid;

use crate::audit::insert_audit;
use crate::{db_err, now_ms, Actor, Db};

/// A reply the AI drafted and the user may edit, approve and send.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReplyDraft {
    pub id: String,
    pub message_id: String,
    pub account_id: String,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub body: String,
    pub status: DraftStatus,
    /// What the app looked up while drafting.
    pub lookups: Vec<Lookup>,
    pub model: Option<String>,
    #[specta(type = Option<f64>)]
    pub approved_at: Option<i64>,
    #[specta(type = Option<f64>)]
    pub sent_at: Option<i64>,
    /// Why the last send failed.
    pub last_error: Option<String>,
    #[specta(type = f64)]
    pub created_at: i64,
    #[specta(type = f64)]
    pub updated_at: i64,
}

/// The parts of a draft the user can change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DraftContent {
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub body: String,
}

impl DraftContent {
    /// The hash approval stores and sending checks.
    pub fn hash(&self) -> String {
        let canonical = serde_json::json!({
            "to": self.to,
            "cc": self.cc,
            "subject": self.subject,
            "body": self.body,
        });
        hex::encode(Sha256::digest(canonical.to_string().as_bytes()))
    }

    fn normalized(&self) -> Result<Self> {
        let clean = |list: &[Address]| -> Result<Vec<Address>> {
            list.iter()
                .map(|a| Address {
                    name: a.name.trim().to_string(),
                    addr: a.addr.trim().to_string(),
                })
                .filter(|a| !a.addr.is_empty())
                .map(|a| {
                    let ok = a.addr.split_once('@').is_some_and(|(l, d)| {
                        !l.is_empty() && d.contains('.') && !a.addr.contains(char::is_whitespace)
                    });
                    if ok {
                        Ok(a)
                    } else {
                        Err(Error::Invalid(format!(
                            "{} is not an email address",
                            a.addr
                        )))
                    }
                })
                .collect()
        };
        let subject = self.subject.replace(['\r', '\n'], " ").trim().to_string();
        Ok(Self {
            to: clean(&self.to)?,
            cc: clean(&self.cc)?,
            subject,
            body: self.body.replace("\r\n", "\n"),
        })
    }
}

/// A new draft from the AI.
#[derive(Debug, Clone)]
pub struct NewDraft {
    pub message_id: String,
    pub account_id: String,
    pub content: DraftContent,
    pub lookups: Vec<Lookup>,
    pub model: String,
}

/// Headers a reply needs from the message it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyHeaders {
    pub account_id: String,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
}

#[derive(sqlx::FromRow)]
struct DraftRow {
    id: String,
    message_id: String,
    account_id: String,
    to_json: String,
    cc_json: String,
    subject: String,
    body: String,
    status: String,
    lookups_json: String,
    model: Option<String>,
    approved_hash: Option<String>,
    approved_at: Option<i64>,
    sent_at: Option<i64>,
    last_error: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl DraftRow {
    fn into_draft(self) -> Result<(ReplyDraft, Option<String>)> {
        Ok((
            ReplyDraft {
                id: self.id,
                message_id: self.message_id,
                account_id: self.account_id,
                to: serde_json::from_str(&self.to_json)?,
                cc: serde_json::from_str(&self.cc_json)?,
                subject: self.subject,
                body: self.body,
                status: DraftStatus::parse(&self.status),
                // Lookups are a record for the user. An unreadable one
                // must not hide the draft.
                lookups: serde_json::from_str(&self.lookups_json).unwrap_or_default(),
                model: self.model,
                approved_at: self.approved_at,
                sent_at: self.sent_at,
                last_error: self.last_error,
                created_at: self.created_at,
                updated_at: self.updated_at,
            },
            self.approved_hash,
        ))
    }
}

impl ReplyDraft {
    pub fn content(&self) -> DraftContent {
        DraftContent {
            to: self.to.clone(),
            cc: self.cc.clone(),
            subject: self.subject.clone(),
            body: self.body.clone(),
        }
    }
}

/// A question for the user.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: String,
    /// The message that led to it, if any.
    pub message_id: Option<String>,
    pub kind: LookupKind,
    pub item: String,
    pub question: String,
    /// File passages that may help the user answer.
    pub hints: Vec<FileHint>,
    pub answer: Option<String>,
    pub status: QuestionStatus,
    #[specta(type = f64)]
    pub created_at: i64,
    #[specta(type = Option<f64>)]
    pub answered_at: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct QuestionRow {
    id: String,
    message_id: Option<String>,
    kind: String,
    item: String,
    question: String,
    hints_json: String,
    answer: Option<String>,
    status: String,
    created_at: i64,
    answered_at: Option<i64>,
}

impl From<QuestionRow> for Question {
    fn from(r: QuestionRow) -> Self {
        Self {
            id: r.id,
            message_id: r.message_id,
            kind: kind_parse(&r.kind),
            item: r.item,
            question: r.question,
            hints: serde_json::from_str(&r.hints_json).unwrap_or_default(),
            answer: r.answer,
            status: QuestionStatus::parse(&r.status),
            created_at: r.created_at,
            answered_at: r.answered_at,
        }
    }
}

fn kind_str(k: LookupKind) -> &'static str {
    match k {
        LookupKind::Price => "price",
        LookupKind::Info => "info",
    }
}

fn kind_parse(s: &str) -> LookupKind {
    if s == "info" {
        LookupKind::Info
    } else {
        LookupKind::Price
    }
}

const QUESTION_COLS: &str =
    "id, message_id, kind, item, question, hints_json, answer, status, created_at, answered_at";

/// Counts for the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCounts {
    /// Drafts waiting for the user: draft, approved or stuck sending.
    pub drafts: u32,
    pub open_questions: u32,
}

impl Db {
    // ---- drafts ----

    /// What a reply to `message_id` needs from the original message.
    pub async fn reply_headers(&self, message_id: &str) -> Result<ReplyHeaders> {
        let row: Option<(String, Option<String>, Option<String>)> =
            sqlx::query_as("SELECT account_id, message_id, in_reply_to FROM messages WHERE id = ?")
                .bind(message_id)
                .fetch_optional(self.pool())
                .await
                .map_err(db_err)?;
        let (account_id, message_id_header, in_reply_to) =
            row.ok_or_else(|| Error::NotFound(format!("message {message_id}")))?;
        Ok(ReplyHeaders {
            account_id,
            message_id: message_id_header,
            in_reply_to,
        })
    }

    /// Saves a new AI draft. Earlier open drafts for the same message are
    /// discarded, so each message has at most one draft in play.
    pub async fn create_draft(&self, d: &NewDraft) -> Result<ReplyDraft> {
        let content = d.content.normalized()?;
        let id = Uuid::now_v7().to_string();
        let now = now_ms();
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        sqlx::query(
            "UPDATE reply_drafts SET status = 'discarded', approved_hash = NULL, updated_at = ?
             WHERE message_id = ? AND status IN ('draft', 'approved')",
        )
        .bind(now)
        .bind(&d.message_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "INSERT INTO reply_drafts (id, message_id, account_id, to_json, cc_json, subject, body,
                 status, lookups_json, model, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 'draft', ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&d.message_id)
        .bind(&d.account_id)
        .bind(serde_json::to_string(&content.to)?)
        .bind(serde_json::to_string(&content.cc)?)
        .bind(&content.subject)
        .bind(&content.body)
        .bind(serde_json::to_string(&d.lookups)?)
        .bind(&d.model)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(x) if x.is_foreign_key_violation() => {
                Error::NotFound(format!("message {}", d.message_id))
            }
            _ => db_err(e),
        })?;
        insert_audit(
            &mut *tx,
            Actor::Agent,
            "draft.create",
            Some(&id),
            Some(serde_json::json!({ "messageId": d.message_id, "model": d.model })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        self.draft(&id).await
    }

    async fn draft_row(&self, id: &str) -> Result<(ReplyDraft, Option<String>)> {
        let row: Option<DraftRow> = sqlx::query_as("SELECT * FROM reply_drafts WHERE id = ?")
            .bind(id)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        row.ok_or_else(|| Error::NotFound(format!("draft {id}")))?
            .into_draft()
    }

    pub async fn draft(&self, id: &str) -> Result<ReplyDraft> {
        Ok(self.draft_row(id).await?.0)
    }

    /// The newest draft for a message that was not thrown away.
    pub async fn latest_draft(&self, message_id: &str) -> Result<Option<ReplyDraft>> {
        let row: Option<DraftRow> = sqlx::query_as(
            "SELECT * FROM reply_drafts WHERE message_id = ? AND status != 'discarded'
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .bind(message_id)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        row.map(|r| r.into_draft().map(|d| d.0)).transpose()
    }

    /// Drafts waiting on the user, newest change first.
    pub async fn open_drafts(&self, limit: u32) -> Result<Vec<ReplyDraft>> {
        let rows: Vec<DraftRow> = sqlx::query_as(
            "SELECT * FROM reply_drafts WHERE status IN ('draft', 'approved', 'sending')
             ORDER BY updated_at DESC, id DESC LIMIT ?",
        )
        .bind(limit as i64)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        rows.into_iter()
            .map(|r| r.into_draft().map(|d| d.0))
            .collect()
    }

    /// Saves the user's edits. An approved draft goes back to draft, so
    /// it needs approving again before it can be sent.
    pub async fn update_draft(&self, id: &str, content: &DraftContent) -> Result<ReplyDraft> {
        let content = content.normalized()?;
        let (before, _) = self.draft_row(id).await?;
        if !matches!(before.status, DraftStatus::Draft | DraftStatus::Approved) {
            return Err(Error::Invalid(
                "this draft was sent or thrown away, so it cannot change".into(),
            ));
        }
        if before.content() == content {
            return Ok(before);
        }
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE reply_drafts SET to_json = ?, cc_json = ?, subject = ?, body = ?,
                 status = 'draft', approved_hash = NULL, approved_at = NULL, updated_at = ?
             WHERE id = ? AND status IN ('draft', 'approved')",
        )
        .bind(serde_json::to_string(&content.to)?)
        .bind(serde_json::to_string(&content.cc)?)
        .bind(&content.subject)
        .bind(&content.body)
        .bind(now_ms())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::Invalid("the draft changed, open it again".into()));
        }
        if before.status == DraftStatus::Approved {
            insert_audit(&mut *tx, Actor::User, "draft.unapprove", Some(id), None).await?;
        }
        tx.commit().await.map_err(db_err)?;
        self.draft(id).await
    }

    /// Approves the draft exactly as it is now.
    pub async fn approve_draft(&self, id: &str) -> Result<ReplyDraft> {
        let (d, _) = self.draft_row(id).await?;
        if d.status != DraftStatus::Draft {
            return Err(Error::Invalid("only a draft can be approved".into()));
        }
        if d.to.is_empty() {
            return Err(Error::Invalid("add who the reply goes to".into()));
        }
        if d.body.trim().is_empty() {
            return Err(Error::Invalid("the reply is empty".into()));
        }
        if has_gaps(&d.body) {
            return Err(Error::Invalid(
                "fill in the parts marked [[ ]] before approving".into(),
            ));
        }
        let hash = d.content().hash();
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE reply_drafts SET status = 'approved', approved_hash = ?, approved_at = ?,
                 last_error = NULL, updated_at = ?
             WHERE id = ? AND status = 'draft' AND to_json = ? AND cc_json = ? AND subject = ? AND body = ?",
        )
        .bind(&hash)
        .bind(now_ms())
        .bind(now_ms())
        .bind(id)
        .bind(serde_json::to_string(&d.to)?)
        .bind(serde_json::to_string(&d.cc)?)
        .bind(&d.subject)
        .bind(&d.body)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::Invalid("the draft changed, check it again".into()));
        }
        insert_audit(
            &mut *tx,
            Actor::User,
            "draft.approve",
            Some(id),
            Some(serde_json::json!({ "hash": hash })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        self.draft(id).await
    }

    /// Takes an approved draft for sending. Fails unless it is approved and
    /// its content still matches the approved hash. On success the draft
    /// is marked `sending`, so a second click cannot send it twice.
    pub async fn claim_for_send(&self, id: &str) -> Result<ReplyDraft> {
        let (d, approved_hash) = self.draft_row(id).await?;
        if d.status != DraftStatus::Approved {
            return Err(Error::Invalid("approve the draft before sending it".into()));
        }
        let hash = d.content().hash();
        if approved_hash.as_deref() != Some(hash.as_str()) {
            return Err(Error::Invalid(
                "the draft changed after it was approved, approve it again".into(),
            ));
        }
        let res = sqlx::query(
            "UPDATE reply_drafts SET status = 'sending', updated_at = ?
             WHERE id = ? AND status = 'approved' AND approved_hash = ?",
        )
        .bind(now_ms())
        .bind(id)
        .bind(&hash)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::Invalid("the draft changed, check it again".into()));
        }
        Ok(ReplyDraft {
            status: DraftStatus::Sending,
            ..d
        })
    }

    /// Records how a send went. A failed send goes back to approved, with
    /// the reason, so the user can try again.
    pub async fn finish_send(
        &self,
        id: &str,
        outcome: std::result::Result<(), String>,
    ) -> Result<ReplyDraft> {
        let now = now_ms();
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        match &outcome {
            Ok(()) => {
                sqlx::query(
                    "UPDATE reply_drafts SET status = 'sent', sent_at = ?, last_error = NULL, updated_at = ?
                     WHERE id = ? AND status = 'sending'",
                )
                .bind(now)
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                insert_audit(&mut *tx, Actor::User, "draft.send", Some(id), None).await?;
            }
            Err(e) => {
                sqlx::query(
                    "UPDATE reply_drafts SET status = 'approved', last_error = ?, updated_at = ?
                     WHERE id = ? AND status = 'sending'",
                )
                .bind(e)
                .bind(now)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                insert_audit(
                    &mut *tx,
                    Actor::User,
                    "draft.send_failed",
                    Some(id),
                    Some(serde_json::json!({ "error": e })),
                )
                .await?;
            }
        }
        tx.commit().await.map_err(db_err)?;
        self.draft(id).await
    }

    /// Puts a draft stuck in `sending` (the app closed mid send) back to
    /// draft. The user checks their sent mail first.
    pub async fn reopen_draft(&self, id: &str) -> Result<ReplyDraft> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE reply_drafts SET status = 'draft', approved_hash = NULL, approved_at = NULL, updated_at = ?
             WHERE id = ? AND status IN ('sending', 'approved')",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::Invalid(
                "only an approved or unfinished draft can go back to draft".into(),
            ));
        }
        insert_audit(&mut *tx, Actor::User, "draft.unapprove", Some(id), None).await?;
        tx.commit().await.map_err(db_err)?;
        self.draft(id).await
    }

    pub async fn discard_draft(&self, id: &str) -> Result<()> {
        let res = sqlx::query(
            "UPDATE reply_drafts SET status = 'discarded', approved_hash = NULL, updated_at = ?
             WHERE id = ? AND status IN ('draft', 'approved')",
        )
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::Invalid(
                "only a draft that was not sent can be thrown away".into(),
            ));
        }
        Ok(())
    }

    // ---- questions ----

    /// Asks the user something. An open question on the same topic is
    /// reused, with fresh hints, so the user is not asked twice.
    pub async fn ask_question(
        &self,
        kind: LookupKind,
        item: &str,
        question: &str,
        message_id: Option<&str>,
        hints: &[FileHint],
    ) -> Result<Question> {
        let topic = normalize_topic(item);
        if topic.is_empty() {
            return Err(Error::Invalid("nothing to ask about".into()));
        }
        let hints_json = serde_json::to_string(hints)?;
        let existing: Option<(String,)> = sqlx::query_as(
            "SELECT id FROM questions WHERE kind = ? AND topic = ? AND status = 'open'
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(kind_str(kind))
        .bind(&topic)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        if let Some((id,)) = existing {
            sqlx::query(
                "UPDATE questions SET hints_json = ?, message_id = COALESCE(message_id, ?) WHERE id = ?",
            )
            .bind(&hints_json)
            .bind(message_id)
            .bind(&id)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
            return self.question(&id).await;
        }
        let id = Uuid::now_v7().to_string();
        sqlx::query(
            "INSERT INTO questions (id, message_id, kind, topic, item, question, hints_json, status, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 'open', ?)",
        )
        .bind(&id)
        .bind(message_id)
        .bind(kind_str(kind))
        .bind(&topic)
        .bind(item.trim())
        .bind(question.trim())
        .bind(&hints_json)
        .bind(now_ms())
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        self.question(&id).await
    }

    pub async fn question(&self, id: &str) -> Result<Question> {
        let sql = format!("SELECT {QUESTION_COLS} FROM questions WHERE id = ?");
        let row: Option<QuestionRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        Ok(row
            .ok_or_else(|| Error::NotFound(format!("question {id}")))?
            .into())
    }

    /// Questions with a status, newest first. `None` lists all.
    pub async fn questions(
        &self,
        status: Option<QuestionStatus>,
        limit: u32,
    ) -> Result<Vec<Question>> {
        let sql = format!(
            "SELECT {QUESTION_COLS} FROM questions WHERE (?1 IS NULL OR status = ?1)
             ORDER BY COALESCE(answered_at, created_at) DESC, id DESC LIMIT ?2"
        );
        let rows: Vec<QuestionRow> = sqlx::query_as(&sql)
            .bind(status.map(|s| s.as_str()))
            .bind(limit as i64)
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn questions_by_ids(&self, ids: &[String]) -> Result<Vec<Question>> {
        let mut out = Vec::new();
        for id in ids {
            match self.question(id).await {
                Ok(q) => out.push(q),
                Err(Error::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// The newest answer on exactly this topic, if the user gave one.
    pub async fn answer_for(&self, kind: LookupKind, item: &str) -> Result<Option<Question>> {
        let topic = normalize_topic(item);
        let sql = format!(
            "SELECT {QUESTION_COLS} FROM questions WHERE kind = ? AND topic = ? AND status = 'answered'
             ORDER BY answered_at DESC LIMIT 1"
        );
        let row: Option<QuestionRow> = sqlx::query_as(&sql)
            .bind(kind_str(kind))
            .bind(&topic)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    /// Saves the user's answer. Later drafts use it, so it is audited.
    pub async fn answer_question(&self, id: &str, answer: &str) -> Result<Question> {
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(Error::Invalid("type an answer first".into()));
        }
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE questions SET answer = ?, status = 'answered', answered_at = ? WHERE id = ?",
        )
        .bind(answer)
        .bind(now_ms())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("question {id}")));
        }
        insert_audit(
            &mut *tx,
            Actor::User,
            "question.answer",
            Some(id),
            Some(serde_json::json!({ "answer": answer })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        self.question(id).await
    }

    pub async fn dismiss_question(&self, id: &str) -> Result<()> {
        let res = sqlx::query("UPDATE questions SET status = 'dismissed' WHERE id = ?")
            .bind(id)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("question {id}")));
        }
        Ok(())
    }

    pub async fn review_counts(&self) -> Result<ReviewCounts> {
        let (drafts, open_questions): (i64, i64) = sqlx::query_as(
            "SELECT
                 (SELECT COUNT(*) FROM reply_drafts WHERE status IN ('draft', 'approved', 'sending')),
                 (SELECT COUNT(*) FROM questions WHERE status = 'open')",
        )
        .fetch_one(self.pool())
        .await
        .map_err(db_err)?;
        Ok(ReviewCounts {
            drafts: drafts as u32,
            open_questions: open_questions as u32,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Flags, NewMessage};
    use ps_core::{MailAccount, Protocol, Security};

    pub(crate) async fn db_with_message() -> (Db, String, String) {
        let db = Db::open_in_memory().await.unwrap();
        let acc = db
            .save_account(&MailAccount {
                id: String::new(),
                address: "sales@example.com".into(),
                display_name: String::new(),
                username: String::new(),
                incoming_protocol: Protocol::Pop3,
                incoming_host: "mail.example.com".into(),
                incoming_port: 995,
                incoming_security: Security::Tls,
                smtp_host: "smtp.example.com".into(),
                smtp_port: 465,
                smtp_security: Security::Tls,
                smtp_username: String::new(),
                accept_any_cert_name: false,
            })
            .await
            .unwrap();
        let id = db
            .insert_message(&NewMessage {
                account_id: acc.id.clone(),
                folder: "INBOX".into(),
                uidvalidity: 0,
                uid: 1,
                message_id: Some("<abc@customer.sg>".into()),
                in_reply_to: None,
                from: Address {
                    name: "Tan".into(),
                    addr: "tan@customer.sg".into(),
                },
                to: vec![],
                cc: vec![],
                subject: "Quote".into(),
                sent_at: Some(now_ms()),
                snippet: String::new(),
                body_text: "Price for 10 pumps?".into(),
                body_html: None,
                attachments: vec![],
                raw_sha256: "h".into(),
                flags: Flags::default(),
            })
            .await
            .unwrap()
            .unwrap();
        (db, acc.id, id)
    }

    fn content(body: &str) -> DraftContent {
        DraftContent {
            to: vec![Address {
                name: "Tan".into(),
                addr: "tan@customer.sg".into(),
            }],
            cc: vec![],
            subject: "Re: Quote".into(),
            body: body.into(),
        }
    }

    async fn new_draft(db: &Db, acc: &str, msg: &str, body: &str) -> ReplyDraft {
        db.create_draft(&NewDraft {
            message_id: msg.into(),
            account_id: acc.into(),
            content: content(body),
            lookups: vec![],
            model: "m".into(),
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn reply_headers_come_from_the_message() {
        let (db, acc, msg) = db_with_message().await;
        let h = db.reply_headers(&msg).await.unwrap();
        assert_eq!(h.account_id, acc);
        assert_eq!(h.message_id.as_deref(), Some("<abc@customer.sg>"));
        assert!(matches!(
            db.reply_headers("nope").await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn new_draft_replaces_the_open_one() {
        let (db, acc, msg) = db_with_message().await;
        let a = new_draft(&db, &acc, &msg, "first").await;
        assert_eq!(a.status, DraftStatus::Draft);
        let b = new_draft(&db, &acc, &msg, "second").await;
        assert_eq!(
            db.draft(&a.id).await.unwrap().status,
            DraftStatus::Discarded
        );
        assert_eq!(db.latest_draft(&msg).await.unwrap().unwrap().id, b.id);
        assert_eq!(db.open_drafts(10).await.unwrap().len(), 1);
        assert_eq!(db.review_counts().await.unwrap().drafts, 1);
        let audit = db.recent_audit(10).await.unwrap();
        assert!(audit
            .iter()
            .any(|e| e.action == "draft.create" && e.actor == "agent"));
    }

    #[tokio::test]
    async fn bad_address_is_refused() {
        let (db, acc, msg) = db_with_message().await;
        let d = new_draft(&db, &acc, &msg, "hi").await;
        let mut c = d.content();
        c.to[0].addr = "not an address".into();
        assert!(db.update_draft(&d.id, &c).await.is_err());
    }

    #[tokio::test]
    async fn approve_send_flow_checks_the_hash() {
        let (db, acc, msg) = db_with_message().await;
        let d = new_draft(&db, &acc, &msg, "Price is [[price for pumps]].").await;
        // Gaps block approval.
        assert!(db.approve_draft(&d.id).await.is_err());
        // Sending needs approval.
        assert!(db.claim_for_send(&d.id).await.is_err());

        let d = db
            .update_draft(&d.id, &content("Price is S$10.00 each."))
            .await
            .unwrap();
        let d = db.approve_draft(&d.id).await.unwrap();
        assert_eq!(d.status, DraftStatus::Approved);

        // An edit after approval resets it.
        let d = db
            .update_draft(&d.id, &content("Price is S$9.00 each."))
            .await
            .unwrap();
        assert_eq!(d.status, DraftStatus::Draft);
        assert!(db.claim_for_send(&d.id).await.is_err());

        // Tampering with the stored row after approval is caught.
        db.approve_draft(&d.id).await.unwrap();
        sqlx::query("UPDATE reply_drafts SET body = 'changed behind your back' WHERE id = ?")
            .bind(&d.id)
            .execute(db.pool())
            .await
            .unwrap();
        assert!(db.claim_for_send(&d.id).await.is_err());
        sqlx::query("UPDATE reply_drafts SET body = 'Price is S$9.00 each.' WHERE id = ?")
            .bind(&d.id)
            .execute(db.pool())
            .await
            .unwrap();

        let claimed = db.claim_for_send(&d.id).await.unwrap();
        assert_eq!(claimed.status, DraftStatus::Sending);
        // A second click cannot send it twice.
        assert!(db.claim_for_send(&d.id).await.is_err());

        // A failed send goes back to approved with the reason.
        let d = db
            .finish_send(&d.id, Err("server down".into()))
            .await
            .unwrap();
        assert_eq!(d.status, DraftStatus::Approved);
        assert_eq!(d.last_error.as_deref(), Some("server down"));

        db.claim_for_send(&d.id).await.unwrap();
        let d = db.finish_send(&d.id, Ok(())).await.unwrap();
        assert_eq!(d.status, DraftStatus::Sent);
        assert!(d.sent_at.is_some());
        // Sent drafts are final.
        assert!(db.update_draft(&d.id, &content("x")).await.is_err());
        assert!(db.discard_draft(&d.id).await.is_err());

        // The message now counts as replied.
        let m = db.message(&msg).await.unwrap();
        assert!(m.summary.answered);

        let actions: Vec<String> = db
            .recent_audit(50)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.action)
            .collect();
        for a in [
            "draft.approve",
            "draft.unapprove",
            "draft.send_failed",
            "draft.send",
        ] {
            assert!(actions.iter().any(|x| x == a), "missing {a}");
        }
    }

    #[tokio::test]
    async fn stuck_send_can_be_reopened_and_drafts_discarded() {
        let (db, acc, msg) = db_with_message().await;
        let d = new_draft(&db, &acc, &msg, "Hello").await;
        db.approve_draft(&d.id).await.unwrap();
        db.claim_for_send(&d.id).await.unwrap();
        let d = db.reopen_draft(&d.id).await.unwrap();
        assert_eq!(d.status, DraftStatus::Draft);
        assert!(db.reopen_draft(&d.id).await.is_err());
        db.discard_draft(&d.id).await.unwrap();
        assert!(db.latest_draft(&msg).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn questions_are_reused_answered_and_matched() {
        let (db, _acc, msg) = db_with_message().await;
        let hint = FileHint {
            document_id: "d".into(),
            name: "prices.xlsx".into(),
            snippet: "Pump 200 ... 145.00".into(),
        };
        let q = db
            .ask_question(
                LookupKind::Price,
                "Pump-200",
                "Price for Pump-200?",
                Some(&msg),
                &[],
            )
            .await
            .unwrap();
        assert_eq!(q.status, QuestionStatus::Open);
        // Same topic, other spelling: same question, new hints.
        let q2 = db
            .ask_question(
                LookupKind::Price,
                " pump 200 ",
                "Price?",
                None,
                std::slice::from_ref(&hint),
            )
            .await
            .unwrap();
        assert_eq!(q.id, q2.id);
        assert_eq!(q2.hints, vec![hint]);
        assert_eq!(q2.message_id.as_deref(), Some(msg.as_str()));
        assert_eq!(db.review_counts().await.unwrap().open_questions, 1);

        assert!(db
            .answer_for(LookupKind::Price, "pump 200")
            .await
            .unwrap()
            .is_none());
        assert!(db.answer_question(&q.id, "  ").await.is_err());
        let a = db.answer_question(&q.id, "S$145 each").await.unwrap();
        assert_eq!(a.status, QuestionStatus::Answered);
        let found = db
            .answer_for(LookupKind::Price, "PUMP 200")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.answer.as_deref(), Some("S$145 each"));
        // Price answers do not leak into info lookups.
        assert!(db
            .answer_for(LookupKind::Info, "pump 200")
            .await
            .unwrap()
            .is_none());

        assert_eq!(
            db.questions(Some(QuestionStatus::Answered), 10)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(db.questions(None, 10).await.unwrap().len(), 1);
        assert_eq!(
            db.questions_by_ids(&[q.id.clone(), "gone".into()])
                .await
                .unwrap()
                .len(),
            1
        );

        let other = db
            .ask_question(
                LookupKind::Info,
                "delivery to Jurong",
                "When can we deliver?",
                None,
                &[],
            )
            .await
            .unwrap();
        db.dismiss_question(&other.id).await.unwrap();
        assert_eq!(
            db.question(&other.id).await.unwrap().status,
            QuestionStatus::Dismissed
        );
        assert!(db.dismiss_question("gone").await.is_err());
        assert!(db
            .ask_question(LookupKind::Info, "--", "?", None, &[])
            .await
            .is_err());
        assert!(db
            .recent_audit(10)
            .await
            .unwrap()
            .iter()
            .any(|e| e.action == "question.answer"));
    }
}
