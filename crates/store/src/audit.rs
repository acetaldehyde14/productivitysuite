use ps_core::Result;
use serde::Serialize;
use specta::Type;
use uuid::Uuid;

use crate::{db_err, now_ms, Db};

/// Who did something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    User,
    Agent,
    System,
}

impl Actor {
    fn as_str(self) -> &'static str {
        match self {
            Actor::User => "user",
            Actor::Agent => "agent",
            Actor::System => "system",
        }
    }
}

#[derive(Debug, Clone, Serialize, Type, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: String,
    /// Unix milliseconds.
    #[specta(type = f64)]
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub subject: Option<String>,
    pub detail: Option<String>,
}

/// Inserts one audit row using any executor, so callers can put it in the
/// same transaction as the change it records.
pub(crate) async fn insert_audit<'e, E>(
    exec: E,
    actor: Actor,
    action: &str,
    subject: Option<&str>,
    detail: Option<serde_json::Value>,
) -> Result<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(
        "INSERT INTO audit_log (id, at, actor, action, subject, detail) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(now_ms())
    .bind(actor.as_str())
    .bind(action)
    .bind(subject)
    .bind(detail.map(|d| d.to_string()))
    .execute(exec)
    .await
    .map_err(db_err)?;
    Ok(())
}

impl Db {
    /// Appends one entry. The audit log is append only.
    pub async fn audit(
        &self,
        actor: Actor,
        action: &str,
        subject: Option<&str>,
        detail: Option<serde_json::Value>,
    ) -> Result<()> {
        insert_audit(self.pool(), actor, action, subject, detail).await
    }

    /// Newest entries first.
    pub async fn recent_audit(&self, limit: u32) -> Result<Vec<AuditEntry>> {
        sqlx::query_as("SELECT * FROM audit_log ORDER BY at DESC, id DESC LIMIT ?")
            .bind(limit)
            .fetch_all(self.pool())
            .await
            .map_err(db_err)
    }
}
