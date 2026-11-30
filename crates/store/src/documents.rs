//! Quotes and invoices. Each save keeps the version it replaced.

use ps_core::{DocData, DocKind, Error, Result};
use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;

use crate::audit::insert_audit;
use crate::{db_err, now_ms, Actor, Db};

/// What the document list shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocSummary {
    pub id: String,
    pub kind: DocKind,
    pub title: String,
    pub is_sample: bool,
    #[specta(type = f64)]
    pub version: i64,
    pub has_logo: bool,
    pub source_name: String,
    #[specta(type = f64)]
    pub updated_at: i64,
}

/// One document with its data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub summary: DocSummary,
    pub data: DocData,
    /// What each earlier version was, newest first.
    pub history: Vec<DocVersion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocVersion {
    #[specta(type = f64)]
    pub version: i64,
    pub change: String,
    #[specta(type = f64)]
    pub at: i64,
}

/// A logo picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logo {
    pub bytes: Vec<u8>,
    /// `image/png` or `image/jpeg`.
    pub mime: String,
}

fn check_logo(logo: &Option<Logo>) -> Result<()> {
    if let Some(l) = logo {
        if !matches!(l.mime.as_str(), "image/png" | "image/jpeg") {
            return Err(Error::Invalid(
                "the logo must be a PNG or JPEG picture".into(),
            ));
        }
        if l.bytes.len() > 4 * 1024 * 1024 {
            return Err(Error::Invalid("the logo picture is over 4 MB".into()));
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Row {
    id: String,
    kind: String,
    title: String,
    is_sample: bool,
    version: i64,
    has_logo: bool,
    source_name: String,
    updated_at: i64,
}

impl From<Row> for DocSummary {
    fn from(r: Row) -> Self {
        DocSummary {
            id: r.id,
            kind: DocKind::parse(&r.kind).unwrap_or(DocKind::Quote),
            title: r.title,
            is_sample: r.is_sample,
            version: r.version,
            has_logo: r.has_logo,
            source_name: r.source_name,
            updated_at: r.updated_at,
        }
    }
}

const COLS: &str =
    "id, kind, title, is_sample, version, logo IS NOT NULL AS has_logo, source_name, updated_at";

impl Db {
    /// Saves a new document as version 1. `change` says where it came from.
    pub async fn create_document(
        &self,
        data: &DocData,
        logo: Option<Logo>,
        source_name: &str,
        is_sample: bool,
        change: &str,
    ) -> Result<String> {
        let data = data.validated()?;
        check_logo(&logo)?;
        let id = Uuid::now_v7().to_string();
        let now = now_ms();
        let json = serde_json::to_string(&data)?;
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO sales_docs (id, kind, title, is_sample, data_json, version, logo, logo_mime,
                 source_name, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, 1, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(data.kind.as_str())
        .bind(data.title())
        .bind(is_sample)
        .bind(&json)
        .bind(logo.as_ref().map(|l| l.bytes.clone()))
        .bind(logo.as_ref().map(|l| l.mime.clone()))
        .bind(source_name)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "INSERT INTO sales_doc_versions (document_id, version, data_json, change, created_at)
             VALUES (?, 1, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&json)
        .bind(change)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        insert_audit(
            &mut *tx,
            Actor::User,
            "document.create",
            Some(&id),
            Some(serde_json::json!({ "title": data.title(), "source": source_name, "change": change })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(id)
    }

    pub async fn list_docs(&self) -> Result<Vec<DocSummary>> {
        let rows: Vec<Row> = sqlx::query_as(&format!(
            "SELECT {COLS} FROM sales_docs ORDER BY is_sample DESC, updated_at DESC, id DESC"
        ))
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn doc(&self, id: &str) -> Result<Document> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT data_json FROM sales_docs WHERE id = ?")
                .bind(id)
                .fetch_optional(self.pool())
                .await
                .map_err(db_err)?;
        let (json,) = row.ok_or_else(|| Error::NotFound(format!("document {id}")))?;
        let summary: Row = sqlx::query_as(&format!("SELECT {COLS} FROM sales_docs WHERE id = ?"))
            .bind(id)
            .fetch_one(self.pool())
            .await
            .map_err(db_err)?;
        let history: Vec<(i64, String, i64)> = sqlx::query_as(
            "SELECT version, change, created_at FROM sales_doc_versions
             WHERE document_id = ? ORDER BY version DESC LIMIT 50",
        )
        .bind(id)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(Document {
            summary: summary.into(),
            data: serde_json::from_str(&json)?,
            history: history
                .into_iter()
                .map(|(version, change, at)| DocVersion {
                    version,
                    change,
                    at,
                })
                .collect(),
        })
    }

    /// Saves new data as the next version. `base_version` must be the
    /// version the edit was made from, so two edits cannot overwrite each
    /// other. Returns the new version.
    pub async fn update_document(
        &self,
        id: &str,
        data: &DocData,
        base_version: i64,
        change: &str,
    ) -> Result<i64> {
        let data = data.validated()?;
        let json = serde_json::to_string(&data)?;
        let now = now_ms();
        let next = base_version + 1;
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE sales_docs SET data_json = ?, kind = ?, title = ?, version = ?, updated_at = ?
             WHERE id = ? AND version = ?",
        )
        .bind(&json)
        .bind(data.kind.as_str())
        .bind(data.title())
        .bind(next)
        .bind(now)
        .bind(id)
        .bind(base_version)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            let exists: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM sales_docs WHERE id = ?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
            return Err(match exists {
                None => Error::NotFound(format!("document {id}")),
                Some(_) => Error::Invalid(
                    "the document changed since this edit was made. Try the edit again.".into(),
                ),
            });
        }
        sqlx::query(
            "INSERT INTO sales_doc_versions (document_id, version, data_json, change, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(next)
        .bind(&json)
        .bind(change)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        insert_audit(
            &mut *tx,
            Actor::User,
            "document.update",
            Some(id),
            Some(serde_json::json!({ "version": next, "change": change })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(next)
    }

    /// Brings back the data from before the latest change, as a new version.
    pub async fn undo_document(&self, id: &str) -> Result<i64> {
        let doc = self.doc(id).await?;
        let current = doc.summary.version;
        let prev: Option<(String, String)> = sqlx::query_as(
            "SELECT data_json, change FROM sales_doc_versions
             WHERE document_id = ? AND version < ? ORDER BY version DESC LIMIT 1",
        )
        .bind(id)
        .bind(current)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        let (json, _) = prev.ok_or_else(|| Error::Invalid("there is nothing to undo".into()))?;
        let last = doc
            .history
            .first()
            .map(|v| v.change.clone())
            .unwrap_or_default();
        let data: DocData = serde_json::from_str(&json)?;
        self.update_document(id, &data, current, &format!("Undo: {last}"))
            .await
    }

    pub async fn set_document_sample(&self, id: &str, is_sample: bool) -> Result<()> {
        let res = sqlx::query("UPDATE sales_docs SET is_sample = ?, updated_at = ? WHERE id = ?")
            .bind(is_sample)
            .bind(now_ms())
            .bind(id)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("document {id}")));
        }
        Ok(())
    }

    /// A new document with the same data and logo, as version 1.
    pub async fn copy_document(&self, id: &str) -> Result<String> {
        let doc = self.doc(id).await?;
        let logo = self.document_logo(id).await?;
        let change = format!("Copied from {}", doc.summary.title);
        self.create_document(&doc.data, logo, &doc.summary.source_name, false, &change)
            .await
    }

    pub async fn document_logo(&self, id: &str) -> Result<Option<Logo>> {
        let row: Option<(Option<Vec<u8>>, Option<String>)> =
            sqlx::query_as("SELECT logo, logo_mime FROM sales_docs WHERE id = ?")
                .bind(id)
                .fetch_optional(self.pool())
                .await
                .map_err(db_err)?;
        match row {
            None => Err(Error::NotFound(format!("document {id}"))),
            Some((Some(bytes), Some(mime))) => Ok(Some(Logo { bytes, mime })),
            Some(_) => Ok(None),
        }
    }

    pub async fn set_document_logo(&self, id: &str, logo: Option<Logo>) -> Result<()> {
        check_logo(&logo)?;
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE sales_docs SET logo = ?, logo_mime = ?, updated_at = ? WHERE id = ?",
        )
        .bind(logo.as_ref().map(|l| l.bytes.clone()))
        .bind(logo.as_ref().map(|l| l.mime.clone()))
        .bind(now_ms())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("document {id}")));
        }
        insert_audit(
            &mut *tx,
            Actor::User,
            "document.logo",
            Some(id),
            Some(serde_json::json!({ "removed": logo.is_none() })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    pub async fn delete_document(&self, id: &str) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query("DELETE FROM sales_docs WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("document {id}")));
        }
        insert_audit(&mut *tx, Actor::User, "document.delete", Some(id), None).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ps_core::{DocLine, InfoRow, Party};

    fn data() -> DocData {
        DocData {
            kind: DocKind::Quote,
            company: Party {
                name: "Example Trading Pte Ltd".into(),
                lines: vec!["10 Sample Crescent #03-26".into()],
            },
            date: "2026-03-05".into(),
            customer: Party {
                name: "Acme Semiconductor Pte. Ltd.".into(),
                lines: vec![],
            },
            attn: String::new(),
            number: "260100001".into(),
            currency: "EUR".into(),
            info: vec![InfoRow {
                label: "Payment".into(),
                value: "30 days NET".into(),
            }],
            intro: String::new(),
            lines: vec![DocLine {
                part_no: "10001".into(),
                description: "Widget".into(),
                qty: 1,
                uom: "EA".into(),
                unit_price: 195_103,
            }],
            gst_rate_bp: None,
            notes: String::new(),
            footer: String::new(),
        }
    }

    fn logo() -> Option<Logo> {
        Some(Logo {
            bytes: vec![0x89, b'P', b'N', b'G'],
            mime: "image/png".into(),
        })
    }

    #[tokio::test]
    async fn create_edit_undo_and_history() {
        let db = Db::open_in_memory().await.unwrap();
        let id = db
            .create_document(&data(), logo(), "sample.pdf", true, "Read from sample.pdf")
            .await
            .unwrap();
        let d = db.doc(&id).await.unwrap();
        assert_eq!(
            d.summary.title,
            "Quote 260100001 · Acme Semiconductor Pte. Ltd."
        );
        assert!(d.summary.is_sample && d.summary.has_logo);
        assert_eq!(d.summary.version, 1);

        let mut changed = data();
        changed.company.lines[0] = "10 Sample Crescent #03-27".into();
        assert_eq!(
            db.update_document(&id, &changed, 1, "change our address to #03-27")
                .await
                .unwrap(),
            2
        );
        // An edit made from the old version is refused.
        assert!(db.update_document(&id, &data(), 1, "stale").await.is_err());

        let d = db.doc(&id).await.unwrap();
        assert_eq!(d.data.company.lines[0], "10 Sample Crescent #03-27");
        assert_eq!(d.history.len(), 2);
        assert_eq!(d.history[0].change, "change our address to #03-27");

        assert_eq!(db.undo_document(&id).await.unwrap(), 3);
        let d = db.doc(&id).await.unwrap();
        assert_eq!(d.data.company.lines[0], "10 Sample Crescent #03-26");
        assert!(d.history[0].change.starts_with("Undo: change our address"));

        let audit: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE subject = ?")
            .bind(&id)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(audit, 3);
    }

    #[tokio::test]
    async fn copy_sample_logo_and_delete() {
        let db = Db::open_in_memory().await.unwrap();
        let id = db
            .create_document(&data(), logo(), "sample.pdf", true, "x")
            .await
            .unwrap();
        let copy = db.copy_document(&id).await.unwrap();
        let c = db.doc(&copy).await.unwrap();
        assert!(!c.summary.is_sample);
        assert!(c.summary.has_logo);
        assert_eq!(db.document_logo(&copy).await.unwrap(), logo());

        db.set_document_sample(&copy, true).await.unwrap();
        db.set_document_logo(&copy, None).await.unwrap();
        let list = db.list_docs().await.unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|d| d.is_sample));
        assert!(!list.iter().find(|d| d.id == copy).unwrap().has_logo);

        assert!(db
            .set_document_logo(
                &copy,
                Some(Logo {
                    bytes: vec![1],
                    mime: "image/svg+xml".into()
                })
            )
            .await
            .is_err());

        db.delete_document(&copy).await.unwrap();
        assert!(matches!(db.doc(&copy).await, Err(Error::NotFound(_))));
        assert!(db.delete_document(&copy).await.is_err());
        assert!(db.undo_document(&id).await.is_err());
    }

    #[tokio::test]
    async fn bad_data_is_refused() {
        let db = Db::open_in_memory().await.unwrap();
        let mut d = data();
        d.currency = "euros".into();
        assert!(db.create_document(&d, None, "", false, "x").await.is_err());
    }
}
