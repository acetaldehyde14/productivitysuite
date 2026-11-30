//! Mail accounts, synced messages, AI triage results and digests.

use ps_core::{
    Address, AttachmentInfo, Category, Error, IgnoreRules, MailAccount, Protocol, Result, Security,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use sqlx::{QueryBuilder, Sqlite};
use uuid::Uuid;

use crate::audit::insert_audit;
use crate::{db_err, like_pattern, now_ms, Actor, Db};

/// A parsed message, ready to store. `ps-mail` fills this in.
#[derive(Debug, Clone)]
pub struct NewMessage {
    pub account_id: String,
    pub folder: String,
    pub uidvalidity: u32,
    pub uid: u32,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub sent_at: Option<i64>,
    pub snippet: String,
    pub body_text: String,
    /// Must already be sanitized.
    pub body_html: Option<String>,
    pub attachments: Vec<AttachmentInfo>,
    pub raw_sha256: String,
    pub flags: Flags,
}

/// IMAP flags the app cares about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub seen: bool,
    pub answered: bool,
    pub flagged: bool,
}

/// Sync position for one folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderState {
    pub uidvalidity: u32,
    pub last_uid: u32,
}

/// The AI's verdict on one message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Triage {
    pub category: Category,
    /// 1 high, 2 normal, 3 low.
    pub priority: u8,
    pub needs_reply: bool,
    pub summary: String,
    pub model: String,
}

/// One row in a message list.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MessageSummary {
    pub id: String,
    pub account_id: String,
    pub from: Address,
    pub subject: String,
    pub snippet: String,
    /// Date header, or the time it was stored if the header was missing.
    #[specta(type = f64)]
    pub date: i64,
    pub seen: bool,
    pub answered: bool,
    pub flagged: bool,
    pub handled: bool,
    pub has_attachments: bool,
    pub triage: Option<Triage>,
}

/// Everything the reader needs for one message.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MessageDetail {
    #[serde(flatten)]
    pub summary: MessageSummary,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub body_text: String,
    /// Sanitized HTML, or none for plain text mail.
    pub body_html: Option<String>,
    pub attachments: Vec<AttachmentInfo>,
}

/// Which messages a list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MailView {
    /// Everything not marked done.
    Inbox,
    /// AI says a reply is needed, nobody answered yet, and it is not done.
    NeedsReply,
    /// Marked done in the app.
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MessageQuery {
    pub view: MailView,
    pub category: Option<Category>,
    /// Matches sender, subject and body text.
    pub search: Option<String>,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MailCounts {
    pub inbox: u32,
    pub unread: u32,
    pub needs_reply: u32,
    pub untriaged: u32,
}

/// One ranked entry in a digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DigestItem {
    pub message_id: String,
    pub priority: u8,
    pub category: Category,
    pub from: Address,
    pub subject: String,
    pub summary: String,
    /// Whole days since the message arrived.
    pub age_days: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Digest {
    pub id: String,
    #[specta(type = f64)]
    pub created_at: i64,
    pub overview: String,
    pub items: Vec<DigestItem>,
    pub model: Option<String>,
}

#[derive(sqlx::FromRow)]
struct AccountRow {
    id: String,
    address: String,
    display_name: String,
    username: String,
    incoming_protocol: String,
    incoming_host: String,
    incoming_port: i64,
    incoming_security: String,
    smtp_host: String,
    smtp_port: i64,
    smtp_security: String,
    smtp_username: String,
    accept_any_cert_name: bool,
}

impl From<AccountRow> for MailAccount {
    fn from(r: AccountRow) -> Self {
        MailAccount {
            id: r.id,
            address: r.address,
            display_name: r.display_name,
            username: r.username,
            incoming_protocol: Protocol::parse(&r.incoming_protocol),
            incoming_host: r.incoming_host,
            incoming_port: r.incoming_port as u16,
            incoming_security: Security::parse(&r.incoming_security),
            smtp_host: r.smtp_host,
            smtp_port: r.smtp_port as u16,
            smtp_security: Security::parse(&r.smtp_security),
            smtp_username: r.smtp_username,
            accept_any_cert_name: r.accept_any_cert_name,
        }
    }
}

const SUMMARY_COLS: &str = "m.id, m.account_id, m.from_name, m.from_addr, m.subject, m.snippet,
    COALESCE(m.sent_at, m.received_at) AS date, m.seen,
    (m.answered OR EXISTS (SELECT 1 FROM reply_drafts d WHERE d.message_id = m.id AND d.status = 'sent')) AS answered,
    m.flagged,
    m.handled_at IS NOT NULL AS handled, m.attachments_json != '[]' AS has_attachments,
    t.category, t.priority, t.needs_reply, t.summary AS t_summary, t.model";

/// No reply to the message went out from this app.
const NOT_REPLIED_HERE: &str =
    "NOT EXISTS (SELECT 1 FROM reply_drafts d WHERE d.message_id = m.id AND d.status = 'sent')";

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: String,
    account_id: String,
    from_name: String,
    from_addr: String,
    subject: String,
    snippet: String,
    date: i64,
    seen: bool,
    answered: bool,
    flagged: bool,
    handled: bool,
    has_attachments: bool,
    category: Option<String>,
    priority: Option<i64>,
    needs_reply: Option<bool>,
    t_summary: Option<String>,
    model: Option<String>,
}

impl From<SummaryRow> for MessageSummary {
    fn from(r: SummaryRow) -> Self {
        let triage = match (r.category, r.priority, r.needs_reply, r.t_summary, r.model) {
            (Some(c), Some(p), Some(n), Some(s), Some(m)) => Some(Triage {
                category: Category::parse(&c),
                priority: p.clamp(1, 3) as u8,
                needs_reply: n,
                summary: s,
                model: m,
            }),
            _ => None,
        };
        MessageSummary {
            id: r.id,
            account_id: r.account_id,
            from: Address {
                name: r.from_name,
                addr: r.from_addr,
            },
            subject: r.subject,
            snippet: r.snippet,
            date: r.date,
            seen: r.seen,
            answered: r.answered,
            flagged: r.flagged,
            handled: r.handled,
            has_attachments: r.has_attachments,
            triage,
        }
    }
}

impl Db {
    // ---- accounts ----

    /// Creates or updates an account and records it in the audit log, in one
    /// transaction. Returns the saved account with its id.
    pub async fn save_account(&self, account: &MailAccount) -> Result<MailAccount> {
        let mut a = account.normalized()?;
        let now = now_ms();
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let action = if a.id.is_empty() {
            a.id = Uuid::now_v7().to_string();
            sqlx::query(
                "INSERT INTO mail_accounts (id, address, display_name, username, incoming_protocol,
                     incoming_host, incoming_port, incoming_security, smtp_host, smtp_port,
                     smtp_security, smtp_username, accept_any_cert_name, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&a.id)
            .bind(&a.address)
            .bind(&a.display_name)
            .bind(&a.username)
            .bind(a.incoming_protocol.as_str())
            .bind(&a.incoming_host)
            .bind(a.incoming_port as i64)
            .bind(a.incoming_security.as_str())
            .bind(&a.smtp_host)
            .bind(a.smtp_port as i64)
            .bind(a.smtp_security.as_str())
            .bind(&a.smtp_username)
            .bind(a.accept_any_cert_name)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(d) if d.is_unique_violation() => {
                    Error::Invalid("an account with this address already exists".into())
                }
                _ => db_err(e),
            })?;
            "mail.account.create"
        } else {
            let res = sqlx::query(
                "UPDATE mail_accounts SET address = ?, display_name = ?, username = ?,
                     incoming_protocol = ?, incoming_host = ?, incoming_port = ?,
                     incoming_security = ?, smtp_host = ?, smtp_port = ?, smtp_security = ?,
                     smtp_username = ?, accept_any_cert_name = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(&a.address)
            .bind(&a.display_name)
            .bind(&a.username)
            .bind(a.incoming_protocol.as_str())
            .bind(&a.incoming_host)
            .bind(a.incoming_port as i64)
            .bind(a.incoming_security.as_str())
            .bind(&a.smtp_host)
            .bind(a.smtp_port as i64)
            .bind(a.smtp_security.as_str())
            .bind(&a.smtp_username)
            .bind(a.accept_any_cert_name)
            .bind(now)
            .bind(&a.id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            if res.rows_affected() == 0 {
                return Err(Error::NotFound(format!("mail account {}", a.id)));
            }
            "mail.account.update"
        };
        insert_audit(
            &mut *tx,
            Actor::User,
            action,
            Some(&a.id),
            Some(serde_json::to_value(&a)?),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(a)
    }

    pub async fn accounts(&self) -> Result<Vec<MailAccount>> {
        let rows: Vec<AccountRow> =
            sqlx::query_as("SELECT * FROM mail_accounts ORDER BY created_at, id")
                .fetch_all(self.pool())
                .await
                .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn account(&self, id: &str) -> Result<MailAccount> {
        let row: Option<AccountRow> = sqlx::query_as("SELECT * FROM mail_accounts WHERE id = ?")
            .bind(id)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        row.map(Into::into)
            .ok_or_else(|| Error::NotFound(format!("mail account {id}")))
    }

    /// Removes an account and every message synced for it.
    pub async fn delete_account(&self, id: &str) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query("DELETE FROM mail_accounts WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("mail account {id}")));
        }
        insert_audit(&mut *tx, Actor::User, "mail.account.delete", Some(id), None).await?;
        tx.commit().await.map_err(db_err)
    }

    // ---- sync state ----

    pub async fn folder_state(
        &self,
        account_id: &str,
        folder: &str,
    ) -> Result<Option<FolderState>> {
        let row: Option<(i64, i64)> = sqlx::query_as(
            "SELECT uidvalidity, last_uid FROM mail_folders WHERE account_id = ? AND name = ?",
        )
        .bind(account_id)
        .bind(folder)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        Ok(row.map(|(v, u)| FolderState {
            uidvalidity: v as u32,
            last_uid: u as u32,
        }))
    }

    /// Saves how far sync got. A new UIDVALIDITY drops the messages stored
    /// under the old one, because the server renumbered the folder.
    pub async fn set_folder_state(
        &self,
        account_id: &str,
        folder: &str,
        state: FolderState,
    ) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        sqlx::query(
            "DELETE FROM messages WHERE account_id = ? AND folder = ? AND uidvalidity != ?",
        )
        .bind(account_id)
        .bind(folder)
        .bind(state.uidvalidity as i64)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "INSERT INTO mail_folders (account_id, name, uidvalidity, last_uid, last_sync_at, last_error)
             VALUES (?, ?, ?, ?, ?, NULL)
             ON CONFLICT (account_id, name) DO UPDATE SET uidvalidity = excluded.uidvalidity,
                 last_uid = excluded.last_uid, last_sync_at = excluded.last_sync_at, last_error = NULL",
        )
        .bind(account_id)
        .bind(folder)
        .bind(state.uidvalidity as i64)
        .bind(state.last_uid as i64)
        .bind(now_ms())
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)
    }

    /// Records why the last sync of a folder failed, for the UI.
    pub async fn set_folder_error(
        &self,
        account_id: &str,
        folder: &str,
        error: &str,
    ) -> Result<()> {
        sqlx::query("UPDATE mail_folders SET last_error = ? WHERE account_id = ? AND name = ?")
            .bind(error)
            .bind(account_id)
            .bind(folder)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(())
    }

    /// Last sync time and error for an account's inbox.
    pub async fn sync_status(&self, account_id: &str) -> Result<Option<(i64, Option<String>)>> {
        sqlx::query_as(
            "SELECT last_sync_at, last_error FROM mail_folders WHERE account_id = ? AND name = 'INBOX'",
        )
        .bind(account_id)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)
    }

    // ---- messages ----

    /// Stores a message. Returns its new id, or `None` if it was already stored.
    pub async fn insert_message(&self, m: &NewMessage) -> Result<Option<String>> {
        let id = Uuid::now_v7().to_string();
        let res = sqlx::query(
            "INSERT INTO messages (id, account_id, folder, uidvalidity, uid, message_id, in_reply_to,
                 from_name, from_addr, to_json, cc_json, subject, sent_at, received_at, snippet,
                 body_text, body_html, attachments_json, raw_sha256, seen, answered, flagged)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (account_id, folder, uidvalidity, uid) DO NOTHING",
        )
        .bind(&id)
        .bind(&m.account_id)
        .bind(&m.folder)
        .bind(m.uidvalidity as i64)
        .bind(m.uid as i64)
        .bind(&m.message_id)
        .bind(&m.in_reply_to)
        .bind(&m.from.name)
        .bind(&m.from.addr)
        .bind(serde_json::to_string(&m.to)?)
        .bind(serde_json::to_string(&m.cc)?)
        .bind(&m.subject)
        .bind(m.sent_at)
        .bind(now_ms())
        .bind(&m.snippet)
        .bind(&m.body_text)
        .bind(&m.body_html)
        .bind(serde_json::to_string(&m.attachments)?)
        .bind(&m.raw_sha256)
        .bind(m.flags.seen)
        .bind(m.flags.answered)
        .bind(m.flags.flagged)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        Ok((res.rows_affected() == 1).then_some(id))
    }

    /// Updates flags for messages already stored, by UID.
    pub async fn update_flags(
        &self,
        account_id: &str,
        folder: &str,
        uidvalidity: u32,
        flags: &[(u32, Flags)],
    ) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        for (uid, f) in flags {
            sqlx::query(
                "UPDATE messages SET seen = ?, answered = ?, flagged = ?
                 WHERE account_id = ? AND folder = ? AND uidvalidity = ? AND uid = ?",
            )
            .bind(f.seen)
            .bind(f.answered)
            .bind(f.flagged)
            .bind(account_id)
            .bind(folder)
            .bind(uidvalidity as i64)
            .bind(*uid as i64)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    pub async fn messages(&self, q: &MessageQuery) -> Result<Vec<MessageSummary>> {
        let mut b: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT ");
        b.push(SUMMARY_COLS);
        b.push(" FROM messages m LEFT JOIN triage t ON t.message_id = m.id WHERE 1 = 1");
        match q.view {
            MailView::Inbox => {
                b.push(" AND m.handled_at IS NULL");
            }
            MailView::NeedsReply => {
                b.push(" AND m.handled_at IS NULL AND m.answered = 0 AND t.needs_reply = 1 AND ")
                    .push(NOT_REPLIED_HERE);
            }
            MailView::Done => {
                b.push(" AND m.handled_at IS NOT NULL");
            }
        }
        if let Some(c) = q.category {
            b.push(" AND t.category = ").push_bind(c.as_str());
        }
        if let Some(s) = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let pat = like_pattern(s);
            b.push(" AND (m.subject LIKE ")
                .push_bind(pat.clone())
                .push(" ESCAPE '\\' OR m.from_name LIKE ")
                .push_bind(pat.clone())
                .push(" ESCAPE '\\' OR m.from_addr LIKE ")
                .push_bind(pat.clone())
                .push(" ESCAPE '\\' OR m.body_text LIKE ")
                .push_bind(pat)
                .push(" ESCAPE '\\')");
        }
        if q.view == MailView::NeedsReply {
            b.push(" ORDER BY t.priority, date DESC, m.id DESC");
        } else {
            b.push(" ORDER BY date DESC, m.id DESC");
        }
        b.push(" LIMIT ")
            .push_bind(q.limit.min(500) as i64)
            .push(" OFFSET ")
            .push_bind(q.offset as i64);
        let rows: Vec<SummaryRow> = b
            .build_query_as()
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn message(&self, id: &str) -> Result<MessageDetail> {
        let sql = format!(
            "SELECT {SUMMARY_COLS} FROM messages m LEFT JOIN triage t ON t.message_id = m.id WHERE m.id = ?"
        );
        let row: Option<SummaryRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        let summary: MessageSummary = row
            .ok_or_else(|| Error::NotFound(format!("message {id}")))?
            .into();
        let (to, cc, body_text, body_html, attachments): (String, String, String, Option<String>, String) =
            sqlx::query_as(
                "SELECT to_json, cc_json, body_text, body_html, attachments_json FROM messages WHERE id = ?",
            )
            .bind(id)
            .fetch_one(self.pool())
            .await
            .map_err(db_err)?;
        Ok(MessageDetail {
            summary,
            to: serde_json::from_str(&to)?,
            cc: serde_json::from_str(&cc)?,
            body_text,
            body_html,
            attachments: serde_json::from_str(&attachments)?,
        })
    }

    /// Recent mail from a customer's email address or domains.
    pub async fn customer_messages(
        &self,
        customer_id: &str,
        limit: u32,
    ) -> Result<Vec<MessageSummary>> {
        let sql = format!(
            "SELECT {SUMMARY_COLS} FROM messages m LEFT JOIN triage t ON t.message_id = m.id
             WHERE lower(m.from_addr) = (SELECT email FROM customers WHERE id = ?1 AND email != '')
                OR substr(lower(m.from_addr), instr(m.from_addr, '@') + 1) IN (
                    SELECT domain FROM customer_domains WHERE customer_id = ?1)
             ORDER BY date DESC, m.id DESC LIMIT ?2"
        );
        let rows: Vec<SummaryRow> = sqlx::query_as(&sql)
            .bind(customer_id)
            .bind(limit as i64)
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Marks a message done in the app, or brings it back to the inbox.
    /// This never touches the mail server.
    pub async fn set_handled(&self, id: &str, handled: bool) -> Result<()> {
        let res = sqlx::query("UPDATE messages SET handled_at = ? WHERE id = ?")
            .bind(handled.then(now_ms))
            .bind(id)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("message {id}")));
        }
        Ok(())
    }

    pub async fn mail_counts(&self) -> Result<MailCounts> {
        let (inbox, unread, needs_reply, untriaged): (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT
                 COUNT(*),
                 COALESCE(SUM(m.seen = 0), 0),
                 COALESCE(SUM(m.answered = 0 AND t.needs_reply = 1 AND NOT EXISTS (
                     SELECT 1 FROM reply_drafts d WHERE d.message_id = m.id AND d.status = 'sent')), 0),
                 COALESCE(SUM(t.message_id IS NULL), 0)
             FROM messages m LEFT JOIN triage t ON t.message_id = m.id
             WHERE m.handled_at IS NULL",
        )
        .fetch_one(self.pool())
        .await
        .map_err(db_err)?;
        Ok(MailCounts {
            inbox: inbox as u32,
            unread: unread as u32,
            needs_reply: needs_reply as u32,
            untriaged: untriaged as u32,
        })
    }

    // ---- triage ----

    /// Messages with no triage yet, newest first. Skips ones marked done.
    pub async fn untriaged(&self, limit: u32) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT m.id FROM messages m LEFT JOIN triage t ON t.message_id = m.id
             WHERE t.message_id IS NULL AND m.handled_at IS NULL
             ORDER BY COALESCE(m.sent_at, m.received_at) DESC LIMIT ?",
        )
        .bind(limit as i64)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    /// The SHA-256 of a message's raw `.eml` file in the mail store.
    pub async fn raw_hash(&self, id: &str) -> Result<String> {
        let row: Option<(String,)> = sqlx::query_as("SELECT raw_sha256 FROM messages WHERE id = ?")
            .bind(id)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        row.map(|(h,)| h)
            .ok_or_else(|| Error::NotFound(format!("message {id}")))
    }

    /// Files away untriaged mail that matches an ignore rule, newest first,
    /// up to `limit`. Each match gets a triage row naming the rule and is
    /// marked done, in one transaction. No AI is involved, and the mail
    /// server is not touched. Returns how many were filed.
    pub async fn apply_ignore_rules(&self, rules: &IgnoreRules, limit: u32) -> Result<u32> {
        if rules.is_empty() {
            return Ok(0);
        }
        let rows: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT m.id, m.from_name, m.from_addr, m.subject
             FROM messages m LEFT JOIN triage t ON t.message_id = m.id
             WHERE t.message_id IS NULL AND m.handled_at IS NULL
             ORDER BY COALESCE(m.sent_at, m.received_at) DESC LIMIT ?",
        )
        .bind(limit as i64)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        let mut filed = 0;
        for (id, from_name, from_addr, subject) in rows {
            let Some(rule) = rules.matching(&from_name, &from_addr, &subject) else {
                continue;
            };
            let now = now_ms();
            let mut tx = self.pool().begin().await.map_err(db_err)?;
            sqlx::query(
                "INSERT INTO triage (message_id, category, priority, needs_reply, summary, model, created_at)
                 VALUES (?, ?, 3, 0, ?, 'rule', ?)
                 ON CONFLICT (message_id) DO NOTHING",
            )
            .bind(&id)
            .bind(Category::Other.as_str())
            .bind(format!("Filed away by the rule \"{rule}\"."))
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            sqlx::query("UPDATE messages SET handled_at = ? WHERE id = ? AND handled_at IS NULL")
                .bind(now)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            tx.commit().await.map_err(db_err)?;
            filed += 1;
        }
        Ok(filed)
    }

    /// Saves or replaces the triage for a message.
    pub async fn save_triage(&self, message_id: &str, t: &Triage) -> Result<()> {
        sqlx::query(
            "INSERT INTO triage (message_id, category, priority, needs_reply, summary, model, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (message_id) DO UPDATE SET category = excluded.category,
                 priority = excluded.priority, needs_reply = excluded.needs_reply,
                 summary = excluded.summary, model = excluded.model, created_at = excluded.created_at",
        )
        .bind(message_id)
        .bind(t.category.as_str())
        .bind(t.priority.clamp(1, 3) as i64)
        .bind(t.needs_reply)
        .bind(&t.summary)
        .bind(&t.model)
        .bind(now_ms())
        .execute(self.pool())
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
                Error::NotFound(format!("message {message_id}"))
            }
            _ => db_err(e),
        })?;
        Ok(())
    }

    // ---- digest ----

    /// Open messages that need a reply and arrived after `since_ms`, most
    /// urgent first.
    pub async fn digest_candidates(
        &self,
        since_ms: i64,
        limit: u32,
    ) -> Result<Vec<MessageSummary>> {
        let sql = format!(
            "SELECT {SUMMARY_COLS} FROM messages m JOIN triage t ON t.message_id = m.id
             WHERE m.handled_at IS NULL AND m.answered = 0 AND t.needs_reply = 1
               AND COALESCE(m.sent_at, m.received_at) >= ?
             ORDER BY t.priority, date ASC, m.id LIMIT ?"
        );
        let rows: Vec<SummaryRow> = sqlx::query_as(&sql)
            .bind(since_ms)
            .bind(limit as i64)
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn save_digest(
        &self,
        overview: &str,
        items: &[DigestItem],
        model: Option<&str>,
    ) -> Result<Digest> {
        let d = Digest {
            id: Uuid::now_v7().to_string(),
            created_at: now_ms(),
            overview: overview.to_string(),
            items: items.to_vec(),
            model: model.map(str::to_string),
        };
        sqlx::query("INSERT INTO digests (id, created_at, overview, items_json, model) VALUES (?, ?, ?, ?, ?)")
            .bind(&d.id)
            .bind(d.created_at)
            .bind(&d.overview)
            .bind(serde_json::to_string(&d.items)?)
            .bind(&d.model)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(d)
    }

    pub async fn latest_digest(&self) -> Result<Option<Digest>> {
        let row: Option<(String, i64, String, String, Option<String>)> = sqlx::query_as(
            "SELECT id, created_at, overview, items_json, model FROM digests
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        row.map(|(id, created_at, overview, items, model)| {
            Ok(Digest {
                id,
                created_at,
                overview,
                items: serde_json::from_str(&items)?,
                model,
            })
        })
        .transpose()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn account() -> MailAccount {
        MailAccount {
            id: String::new(),
            address: "sales@example.com".into(),
            display_name: "Sales".into(),
            username: String::new(),
            incoming_protocol: Protocol::Imap,
            incoming_host: "mail.example.com".into(),
            incoming_port: 993,
            incoming_security: Security::Tls,
            smtp_host: "mail.example.com".into(),
            smtp_port: 465,
            smtp_security: Security::Tls,
            smtp_username: String::new(),
            accept_any_cert_name: false,
        }
    }

    pub(crate) fn new_message(account_id: &str, uid: u32, subject: &str) -> NewMessage {
        NewMessage {
            account_id: account_id.into(),
            folder: "INBOX".into(),
            uidvalidity: 7,
            uid,
            message_id: Some(format!("<{uid}@example.com>")),
            in_reply_to: None,
            from: Address {
                name: "Tan Mei Ling".into(),
                addr: "meiling@customer.sg".into(),
            },
            to: vec![Address {
                name: String::new(),
                addr: "sales@example.com".into(),
            }],
            cc: vec![],
            subject: subject.into(),
            sent_at: Some(1_700_000_000_000 + uid as i64 * 60_000),
            snippet: "Please quote 200 units".into(),
            body_text: "Please quote 200 units of part 50% off?".into(),
            body_html: None,
            attachments: vec![],
            raw_sha256: format!("hash{uid}"),
            flags: Flags::default(),
        }
    }

    fn triage(needs_reply: bool, priority: u8) -> Triage {
        Triage {
            category: Category::QuoteRequest,
            priority,
            needs_reply,
            summary: "Wants a quote".into(),
            model: "test-model".into(),
        }
    }

    async fn setup() -> (Db, String) {
        let db = Db::open_in_memory().await.unwrap();
        let a = db.save_account(&account()).await.unwrap();
        (db, a.id)
    }

    #[tokio::test]
    async fn ignore_rules_file_away_matching_mail() {
        let (db, acc) = setup().await;
        let mut bank = new_message(&acc, 1, "Funds Transfer Successful");
        bank.from = Address {
            name: "OCBC Bank".into(),
            addr: "notifications@ocbc.com".into(),
        };
        bank.raw_sha256 = "bank".into();
        let bank = db.insert_message(&bank).await.unwrap().unwrap();
        let customer = db
            .insert_message(&new_message(&acc, 2, "Quote please"))
            .await
            .unwrap()
            .unwrap();

        let rules = IgnoreRules::new(&ps_core::default_ignore_rules()).unwrap();
        assert_eq!(db.apply_ignore_rules(&rules, 100).await.unwrap(), 1);

        let b = db.message(&bank).await.unwrap().summary;
        assert!(b.handled);
        let t = b.triage.unwrap();
        assert_eq!(t.model, "rule");
        assert!(!t.needs_reply);
        assert!(t.summary.contains("OCBC transfer"));

        let c = db.message(&customer).await.unwrap().summary;
        assert!(!c.handled);
        assert!(c.triage.is_none());
        // The customer mail still waits for the AI.
        assert_eq!(db.untriaged(10).await.unwrap(), vec![customer]);
        // Running again files nothing new.
        assert_eq!(db.apply_ignore_rules(&rules, 100).await.unwrap(), 0);
        assert_eq!(
            db.apply_ignore_rules(&IgnoreRules::default(), 100)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn raw_hash_of_a_message() {
        let (db, acc) = setup().await;
        let id = db
            .insert_message(&new_message(&acc, 3, "x"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(db.raw_hash(&id).await.unwrap(), "hash3");
        assert!(matches!(db.raw_hash("nope").await, Err(Error::NotFound(_))));
    }

    #[tokio::test]
    async fn saves_accept_any_cert_name() {
        let db = Db::open_in_memory().await.unwrap();
        let fresh = db.save_account(&account()).await.unwrap();
        assert!(!db.account(&fresh.id).await.unwrap().accept_any_cert_name);

        let mut on = fresh.clone();
        on.accept_any_cert_name = true;
        db.save_account(&on).await.unwrap();
        assert!(db.account(&fresh.id).await.unwrap().accept_any_cert_name);

        let mut other = account();
        other.address = "Accounts@Example.com".into();
        other.accept_any_cert_name = true;
        let other = db.save_account(&other).await.unwrap();
        let got = db.account(&other.id).await.unwrap();
        assert!(got.accept_any_cert_name);
        assert_eq!(got.address, "Accounts@Example.com");
    }

    fn query(view: MailView) -> MessageQuery {
        MessageQuery {
            view,
            category: None,
            search: None,
            limit: 50,
            offset: 0,
        }
    }

    #[tokio::test]
    async fn account_create_update_delete_is_audited() {
        let db = Db::open_in_memory().await.unwrap();
        let mut a = db.save_account(&account()).await.unwrap();
        assert!(!a.id.is_empty());
        assert_eq!(db.accounts().await.unwrap(), vec![a.clone()]);

        a.display_name = "Sales team".into();
        db.save_account(&a).await.unwrap();
        assert_eq!(db.account(&a.id).await.unwrap().display_name, "Sales team");

        // Same address twice is a clear error, not a database error.
        let err = db.save_account(&account()).await.unwrap_err();
        assert!(matches!(err, Error::Invalid(_)));

        db.delete_account(&a.id).await.unwrap();
        assert!(db.accounts().await.unwrap().is_empty());
        assert!(matches!(
            db.delete_account(&a.id).await,
            Err(Error::NotFound(_))
        ));

        let actions: Vec<String> = db
            .recent_audit(10)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.action)
            .collect();
        assert_eq!(
            actions,
            [
                "mail.account.delete",
                "mail.account.update",
                "mail.account.create"
            ]
        );
    }

    #[tokio::test]
    async fn update_of_missing_account_is_not_found() {
        let db = Db::open_in_memory().await.unwrap();
        let mut a = account();
        a.id = "nope".into();
        assert!(matches!(db.save_account(&a).await, Err(Error::NotFound(_))));
    }

    #[tokio::test]
    async fn insert_is_idempotent_and_detail_round_trips() {
        let (db, acc) = setup().await;
        let m = new_message(&acc, 1, "Quote please");
        let id = db.insert_message(&m).await.unwrap().unwrap();
        assert!(db.insert_message(&m).await.unwrap().is_none());

        let d = db.message(&id).await.unwrap();
        assert_eq!(d.summary.subject, "Quote please");
        assert_eq!(d.summary.from.addr, "meiling@customer.sg");
        assert_eq!(d.to.len(), 1);
        assert!(d.summary.triage.is_none());
        assert!(!d.summary.has_attachments);
        assert!(matches!(
            db.message("missing").await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn folder_state_and_uidvalidity_reset() {
        let (db, acc) = setup().await;
        assert!(db.folder_state(&acc, "INBOX").await.unwrap().is_none());
        db.insert_message(&new_message(&acc, 1, "a")).await.unwrap();
        let s = FolderState {
            uidvalidity: 7,
            last_uid: 1,
        };
        db.set_folder_state(&acc, "INBOX", s).await.unwrap();
        assert_eq!(db.folder_state(&acc, "INBOX").await.unwrap(), Some(s));
        assert_eq!(db.mail_counts().await.unwrap().inbox, 1);

        db.set_folder_error(&acc, "INBOX", "login failed")
            .await
            .unwrap();
        let (_, err) = db.sync_status(&acc).await.unwrap().unwrap();
        assert_eq!(err.as_deref(), Some("login failed"));

        // The server renumbered the folder: old rows go.
        db.set_folder_state(
            &acc,
            "INBOX",
            FolderState {
                uidvalidity: 8,
                last_uid: 0,
            },
        )
        .await
        .unwrap();
        assert_eq!(db.mail_counts().await.unwrap().inbox, 0);
        let (_, err) = db.sync_status(&acc).await.unwrap().unwrap();
        assert!(err.is_none());
    }

    #[tokio::test]
    async fn flags_update_by_uid() {
        let (db, acc) = setup().await;
        let id = db
            .insert_message(&new_message(&acc, 3, "x"))
            .await
            .unwrap()
            .unwrap();
        let f = Flags {
            seen: true,
            answered: true,
            flagged: false,
        };
        db.update_flags(&acc, "INBOX", 7, &[(3, f)]).await.unwrap();
        let d = db.message(&id).await.unwrap();
        assert!(d.summary.seen && d.summary.answered);
    }

    #[tokio::test]
    async fn views_search_and_counts() {
        let (db, acc) = setup().await;
        let a = db
            .insert_message(&new_message(&acc, 1, "Quote for pumps"))
            .await
            .unwrap()
            .unwrap();
        let b = db
            .insert_message(&new_message(&acc, 2, "Newsletter"))
            .await
            .unwrap()
            .unwrap();
        let c = db
            .insert_message(&new_message(&acc, 3, "Urgent order"))
            .await
            .unwrap()
            .unwrap();
        db.save_triage(&a, &triage(true, 2)).await.unwrap();
        db.save_triage(
            &b,
            &Triage {
                category: Category::Newsletter,
                ..triage(false, 3)
            },
        )
        .await
        .unwrap();
        db.save_triage(&c, &triage(true, 1)).await.unwrap();

        let inbox = db.messages(&query(MailView::Inbox)).await.unwrap();
        assert_eq!(
            inbox.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            [&c, &b, &a]
        );

        // Needs reply sorts by priority first.
        let nr = db.messages(&query(MailView::NeedsReply)).await.unwrap();
        assert_eq!(
            nr.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            [&c, &a]
        );

        let mut q = query(MailView::Inbox);
        q.category = Some(Category::Newsletter);
        assert_eq!(db.messages(&q).await.unwrap().len(), 1);

        let mut q = query(MailView::Inbox);
        q.search = Some("PUMPS".into());
        assert_eq!(db.messages(&q).await.unwrap()[0].id, a);
        // LIKE wildcards in the search are taken literally.
        q.search = Some("50%".into());
        assert_eq!(db.messages(&q).await.unwrap().len(), 3);
        q.search = Some("5_%".into());
        assert_eq!(db.messages(&q).await.unwrap().len(), 0);

        let counts = db.mail_counts().await.unwrap();
        assert_eq!(
            (
                counts.inbox,
                counts.unread,
                counts.needs_reply,
                counts.untriaged
            ),
            (3, 3, 2, 0)
        );

        db.set_handled(&c, true).await.unwrap();
        assert_eq!(db.messages(&query(MailView::Done)).await.unwrap().len(), 1);
        assert_eq!(db.mail_counts().await.unwrap().needs_reply, 1);
        db.set_handled(&c, false).await.unwrap();
        assert!(db
            .messages(&query(MailView::Done))
            .await
            .unwrap()
            .is_empty());
        assert!(matches!(
            db.set_handled("x", true).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn untriaged_and_triage_replace() {
        let (db, acc) = setup().await;
        let a = db
            .insert_message(&new_message(&acc, 1, "a"))
            .await
            .unwrap()
            .unwrap();
        let b = db
            .insert_message(&new_message(&acc, 2, "b"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(db.untriaged(10).await.unwrap(), [b.clone(), a.clone()]);

        db.save_triage(&a, &triage(true, 2)).await.unwrap();
        db.save_triage(&a, &triage(false, 3)).await.unwrap();
        let t = db.message(&a).await.unwrap().summary.triage.unwrap();
        assert!(!t.needs_reply);
        assert_eq!(t.priority, 3);
        assert_eq!(db.untriaged(10).await.unwrap(), [b]);
        assert!(matches!(
            db.save_triage("missing", &triage(true, 1)).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn digest_candidates_and_storage() {
        let (db, acc) = setup().await;
        let a = db
            .insert_message(&new_message(&acc, 1, "old normal"))
            .await
            .unwrap()
            .unwrap();
        let b = db
            .insert_message(&new_message(&acc, 2, "high"))
            .await
            .unwrap()
            .unwrap();
        let c = db
            .insert_message(&new_message(&acc, 3, "answered"))
            .await
            .unwrap()
            .unwrap();
        db.save_triage(&a, &triage(true, 2)).await.unwrap();
        db.save_triage(&b, &triage(true, 1)).await.unwrap();
        db.save_triage(&c, &triage(true, 1)).await.unwrap();
        db.update_flags(
            &acc,
            "INBOX",
            7,
            &[(
                3,
                Flags {
                    answered: true,
                    ..Flags::default()
                },
            )],
        )
        .await
        .unwrap();

        let got = db.digest_candidates(0, 10).await.unwrap();
        assert_eq!(
            got.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            [&b, &a]
        );
        assert!(db.digest_candidates(i64::MAX, 10).await.unwrap().is_empty());

        assert!(db.latest_digest().await.unwrap().is_none());
        let item = DigestItem {
            message_id: b.clone(),
            priority: 1,
            category: Category::QuoteRequest,
            from: got[0].from.clone(),
            subject: "high".into(),
            summary: "Wants a quote".into(),
            age_days: 0,
        };
        db.save_digest("One urgent quote.", std::slice::from_ref(&item), Some("m"))
            .await
            .unwrap();
        let d = db.latest_digest().await.unwrap().unwrap();
        assert_eq!(d.overview, "One urgent quote.");
        assert_eq!(d.items, vec![item]);
    }

    #[tokio::test]
    async fn deleting_account_removes_its_mail() {
        let (db, acc) = setup().await;
        let id = db
            .insert_message(&new_message(&acc, 1, "a"))
            .await
            .unwrap()
            .unwrap();
        db.save_triage(&id, &triage(true, 1)).await.unwrap();
        db.delete_account(&acc).await.unwrap();
        assert_eq!(db.mail_counts().await.unwrap().inbox, 0);
    }

    #[tokio::test]
    async fn customer_messages_match_email_and_domain() {
        let (db, acc) = setup().await;
        db.insert_message(&new_message(&acc, 1, "Quote please"))
            .await
            .unwrap();
        let mut other = new_message(&acc, 2, "Hello");
        other.from.addr = "Boss@Customer.sg".into();
        db.insert_message(&other).await.unwrap();
        let mut stranger = new_message(&acc, 3, "Spam");
        stranger.from.addr = "x@else.sg".into();
        db.insert_message(&stranger).await.unwrap();

        let mut c = ps_core::Customer::empty();
        c.company = "Customer Pte Ltd".into();
        c.email = "meiling@customer.sg".into();
        let c = db.save_customer(&c).await.unwrap();
        let only_email = db.customer_messages(&c.id, 10).await.unwrap();
        assert_eq!(only_email.len(), 1);

        let mut with_domain = c.clone();
        with_domain.domains = vec!["customer.sg".into()];
        db.save_customer(&with_domain).await.unwrap();
        let all = db.customer_messages(&c.id, 10).await.unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].subject, "Hello");
    }
}
