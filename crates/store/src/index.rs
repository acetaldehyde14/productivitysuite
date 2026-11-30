//! Indexed folders, the files found in them, and their text chunks.
//!
//! The app and the AI reach files by document id only. A raw path from the
//! UI is accepted in one place: adding a root folder the user picked.

use ps_core::{Error, Result};
use serde::Serialize;
use specta::Type;
use uuid::Uuid;

use crate::audit::insert_audit;
use crate::{db_err, now_ms, Actor, Db};

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IndexRoot {
    pub id: String,
    pub path: String,
    #[specta(type = Option<f64>)]
    pub last_scan_at: Option<i64>,
    pub last_error: Option<String>,
    pub documents: u32,
    pub chunks: u32,
    pub errors: u32,
}

#[derive(Debug, Clone, Serialize, Type, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DocumentInfo {
    pub id: String,
    pub root_id: String,
    pub rel_path: String,
    pub name: String,
    pub ext: String,
    #[specta(type = f64)]
    pub size: i64,
    #[specta(type = f64)]
    pub modified_at: i64,
    pub status: String,
    pub error: Option<String>,
    #[specta(type = f64)]
    pub chunk_count: i64,
    #[specta(type = f64)]
    pub indexed_at: i64,
}

/// What the scanner knows about a file already in the index.
#[derive(Debug, Clone)]
pub struct KnownDocument {
    pub id: String,
    pub size: i64,
    pub modified_at: i64,
    pub hash: String,
    pub model: Option<String>,
}

/// A file to store, with its chunks and their vectors.
pub struct NewDocument<'a> {
    pub root_id: &'a str,
    pub rel_path: &'a str,
    pub name: &'a str,
    pub ext: &'a str,
    pub size: i64,
    pub modified_at: i64,
    pub hash: &'a str,
    /// `Err` when text could not be read; the file is kept with the error.
    pub chunks: std::result::Result<Vec<NewChunk>, String>,
    pub model: &'a str,
}

pub struct NewChunk {
    pub page: Option<u32>,
    pub text: String,
    pub embedding: Vec<f32>,
}

/// One chunk found by a search, with where it came from.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChunkHit {
    #[specta(type = f64)]
    pub chunk_id: i64,
    pub document_id: String,
    pub name: String,
    pub rel_path: String,
    pub page: Option<u32>,
    pub text: String,
}

pub fn encode_vector(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn decode_vector(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

impl Db {
    pub async fn index_roots(&self) -> Result<Vec<IndexRoot>> {
        #[allow(clippy::type_complexity)]
        let rows: Vec<(String, String, Option<i64>, Option<String>, i64, i64, i64)> =
            sqlx::query_as(
                "SELECT r.id, r.path, r.last_scan_at, r.last_error,
                (SELECT COUNT(*) FROM documents d WHERE d.root_id = r.id),
                (SELECT COALESCE(SUM(chunk_count), 0) FROM documents d WHERE d.root_id = r.id),
                (SELECT COUNT(*) FROM documents d WHERE d.root_id = r.id AND d.status = 'error')
             FROM index_roots r ORDER BY r.path",
            )
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(id, path, last_scan_at, last_error, d, c, e)| IndexRoot {
                id,
                path,
                last_scan_at,
                last_error,
                documents: d as u32,
                chunks: c as u32,
                errors: e as u32,
            })
            .collect())
    }

    pub async fn index_root(&self, id: &str) -> Result<IndexRoot> {
        self.index_roots()
            .await?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| Error::NotFound(format!("folder {id}")))
    }

    /// Adds a folder the user picked. `path` must already be absolute and
    /// canonical; the caller checks it is a folder.
    pub async fn add_index_root(&self, path: &str) -> Result<String> {
        let id = Uuid::now_v7().to_string();
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query("INSERT INTO index_roots (id, path, created_at) VALUES (?, ?, ?)")
            .bind(&id)
            .bind(path)
            .bind(now_ms())
            .execute(&mut *tx)
            .await;
        if let Err(sqlx::Error::Database(d)) = &res {
            if d.is_unique_violation() {
                return Err(Error::Invalid("that folder is already indexed".into()));
            }
        }
        res.map_err(db_err)?;
        insert_audit(&mut *tx, Actor::User, "index.add_folder", Some(path), None).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(id)
    }

    /// Removes a folder from the index, with all its files and chunks.
    /// Nothing on disk changes.
    pub async fn remove_index_root(&self, id: &str) -> Result<()> {
        let root = self.index_root(id).await?;
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM index_roots WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        insert_audit(
            &mut *tx,
            Actor::User,
            "index.remove_folder",
            Some(&root.path),
            None,
        )
        .await?;
        tx.commit().await.map_err(db_err)
    }

    pub async fn set_root_scanned(&self, id: &str, error: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE index_roots SET last_scan_at = ?, last_error = ? WHERE id = ?")
            .bind(now_ms())
            .bind(error)
            .bind(id)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(())
    }

    /// Every file already indexed under a root, by relative path.
    pub async fn known_documents(
        &self,
        root_id: &str,
    ) -> Result<std::collections::HashMap<String, KnownDocument>> {
        let rows: Vec<(String, String, i64, i64, String, Option<String>)> = sqlx::query_as(
            "SELECT d.id, d.rel_path, d.size, d.modified_at, d.hash,
                (SELECT model FROM chunks c WHERE c.document_id = d.id LIMIT 1)
             FROM documents d WHERE d.root_id = ?",
        )
        .bind(root_id)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(id, rel, size, modified_at, hash, model)| {
                (
                    rel,
                    KnownDocument {
                        id,
                        size,
                        modified_at,
                        hash,
                        model,
                    },
                )
            })
            .collect())
    }

    /// Records that an unchanged file was seen again, with a new mtime.
    pub async fn touch_document(&self, id: &str, modified_at: i64) -> Result<()> {
        sqlx::query("UPDATE documents SET modified_at = ? WHERE id = ?")
            .bind(modified_at)
            .bind(id)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(())
    }

    /// Stores a file and replaces its chunks, in one transaction.
    pub async fn put_document(&self, d: NewDocument<'_>) -> Result<String> {
        let now = now_ms();
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let existing: Option<(String,)> =
            sqlx::query_as("SELECT id FROM documents WHERE root_id = ? AND rel_path = ?")
                .bind(d.root_id)
                .bind(d.rel_path)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        let id = existing
            .map(|e| e.0)
            .unwrap_or_else(|| Uuid::now_v7().to_string());
        let (status, error, chunks) = match &d.chunks {
            Ok(c) if c.is_empty() => ("empty", None, &[][..]),
            Ok(c) => ("indexed", None, &c[..]),
            Err(e) => ("error", Some(e.as_str()), &[][..]),
        };
        sqlx::query(
            "INSERT INTO documents (id, root_id, rel_path, name, ext, size, modified_at, hash,
                status, error, chunk_count, indexed_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, ext = excluded.ext,
                size = excluded.size, modified_at = excluded.modified_at, hash = excluded.hash,
                status = excluded.status, error = excluded.error,
                chunk_count = excluded.chunk_count, indexed_at = excluded.indexed_at",
        )
        .bind(&id)
        .bind(d.root_id)
        .bind(d.rel_path)
        .bind(d.name)
        .bind(d.ext)
        .bind(d.size)
        .bind(d.modified_at)
        .bind(d.hash)
        .bind(status)
        .bind(error)
        .bind(chunks.len() as i64)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query("DELETE FROM chunks WHERE document_id = ?")
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        for (i, c) in chunks.iter().enumerate() {
            sqlx::query(
                "INSERT INTO chunks (document_id, position, page, text, model, embedding)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(i as i64)
            .bind(c.page.map(|p| p as i64))
            .bind(&c.text)
            .bind(d.model)
            .bind(encode_vector(&c.embedding))
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(id)
    }

    /// Drops files that are gone from disk.
    pub async fn delete_documents(&self, ids: &[String]) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        for id in ids {
            sqlx::query("DELETE FROM documents WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    pub async fn documents(&self, root_id: &str, limit: u32) -> Result<Vec<DocumentInfo>> {
        sqlx::query_as(
            "SELECT id, root_id, rel_path, name, ext, size, modified_at, status, error,
                chunk_count, indexed_at
             FROM documents WHERE root_id = ? ORDER BY status = 'indexed', rel_path LIMIT ?",
        )
        .bind(root_id)
        .bind(limit as i64)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)
    }

    pub async fn document(&self, id: &str) -> Result<DocumentInfo> {
        sqlx::query_as(
            "SELECT id, root_id, rel_path, name, ext, size, modified_at, status, error,
                chunk_count, indexed_at FROM documents WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?
        .ok_or_else(|| Error::NotFound(format!("file {id}")))
    }

    /// The full path of an indexed file, for opening it in the OS. Only
    /// files the index found are reachable this way.
    pub async fn document_path(&self, id: &str) -> Result<std::path::PathBuf> {
        let (root, rel): (String, String) = sqlx::query_as(
            "SELECT r.path, d.rel_path FROM documents d JOIN index_roots r ON r.id = d.root_id
             WHERE d.id = ?",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?
        .ok_or_else(|| Error::NotFound(format!("file {id}")))?;
        let mut p = std::path::PathBuf::from(root);
        for part in rel.split('/') {
            p.push(part);
        }
        Ok(p)
    }

    /// Keyword search over chunks, best first. Returns chunk ids.
    pub async fn search_chunks_fts(&self, text: &str, limit: u32) -> Result<Vec<i64>> {
        let Some(q) = crate::fts_query(text) else {
            return Ok(vec![]);
        };
        let rows: Vec<(i64,)> = sqlx::query_as(
            "SELECT rowid FROM chunks_fts WHERE chunks_fts MATCH ? ORDER BY bm25(chunks_fts) LIMIT ?",
        )
        .bind(q)
        .bind(limit as i64)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    /// Every stored vector made by `model`. Search compares them in memory.
    pub async fn chunk_vectors(&self, model: &str) -> Result<Vec<(i64, Vec<f32>)>> {
        let rows: Vec<(i64, Vec<u8>)> =
            sqlx::query_as("SELECT id, embedding FROM chunks WHERE model = ?")
                .bind(model)
                .fetch_all(self.pool())
                .await
                .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(id, b)| (id, decode_vector(&b)))
            .collect())
    }

    pub async fn chunks_by_ids(&self, ids: &[i64]) -> Result<Vec<ChunkHit>> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let row: Option<(i64, String, String, String, Option<i64>, String)> = sqlx::query_as(
                "SELECT c.id, d.id, d.name, d.rel_path, c.page, c.text
                 FROM chunks c JOIN documents d ON d.id = c.document_id WHERE c.id = ?",
            )
            .bind(id)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
            if let Some((chunk_id, document_id, name, rel_path, page, text)) = row {
                out.push(ChunkHit {
                    chunk_id,
                    document_id,
                    name,
                    rel_path,
                    page: page.map(|p| p as u32),
                    text,
                });
            }
        }
        Ok(out)
    }

    /// Text of one indexed file, by id, cut to `max_chars`.
    pub async fn document_text(&self, id: &str, max_chars: usize) -> Result<String> {
        self.document(id).await?;
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT text FROM chunks WHERE document_id = ? ORDER BY position")
                .bind(id)
                .fetch_all(self.pool())
                .await
                .map_err(db_err)?;
        let mut out = String::new();
        for (t,) in rows {
            if out.chars().count() >= max_chars {
                break;
            }
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&t);
        }
        Ok(out.chars().take(max_chars).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(text: &str, v: f32) -> NewChunk {
        NewChunk {
            page: Some(1),
            text: text.into(),
            embedding: vec![v, 1.0 - v],
        }
    }

    #[tokio::test]
    async fn roots_documents_and_chunks() {
        let db = Db::open_in_memory().await.unwrap();
        let root = db.add_index_root("/data/quotes").await.unwrap();
        assert!(db.add_index_root("/data/quotes").await.is_err());

        let doc = |rel: &'static str, chunks| NewDocument {
            root_id: &root,
            rel_path: rel,
            name: rel,
            ext: "txt",
            size: 10,
            modified_at: 1,
            hash: "h",
            chunks,
            model: "m1",
        };
        let a = db
            .put_document(doc(
                "a.txt",
                Ok(vec![
                    chunk("stainless steel bolts M8", 0.9),
                    chunk("delivery terms", 0.1),
                ]),
            ))
            .await
            .unwrap();
        db.put_document(doc("b.pdf", Err("locked PDF".into())))
            .await
            .unwrap();
        db.put_document(doc("c.txt", Ok(vec![]))).await.unwrap();

        let roots = db.index_roots().await.unwrap();
        assert_eq!(
            (roots[0].documents, roots[0].chunks, roots[0].errors),
            (3, 2, 1)
        );
        assert_eq!(
            db.known_documents(&root).await.unwrap()["a.txt"]
                .model
                .as_deref(),
            Some("m1")
        );

        let hits = db.search_chunks_fts("bolts", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        let found = db.chunks_by_ids(&hits).await.unwrap();
        assert_eq!(found[0].document_id, a);
        assert_eq!(db.chunk_vectors("m1").await.unwrap().len(), 2);
        assert!(db.chunk_vectors("m2").await.unwrap().is_empty());
        assert!(db
            .document_text(&a, 1000)
            .await
            .unwrap()
            .contains("delivery"));
        assert_eq!(
            db.document_path(&a).await.unwrap(),
            std::path::PathBuf::from("/data/quotes/a.txt")
        );

        // Reindexing replaces chunks, and the keyword index follows.
        db.put_document(doc("a.txt", Ok(vec![chunk("nuts only", 0.5)])))
            .await
            .unwrap();
        assert!(db.search_chunks_fts("bolts", 10).await.unwrap().is_empty());
        assert_eq!(db.search_chunks_fts("nuts", 10).await.unwrap().len(), 1);

        db.delete_documents(std::slice::from_ref(&a)).await.unwrap();
        assert!(db.search_chunks_fts("nuts", 10).await.unwrap().is_empty());
        assert!(db.document(&a).await.is_err());

        db.remove_index_root(&root).await.unwrap();
        assert!(db.index_roots().await.unwrap().is_empty());
        assert!(db.chunk_vectors("m1").await.unwrap().is_empty());
        let actions: Vec<String> = db
            .recent_audit(10)
            .await
            .unwrap()
            .into_iter()
            .map(|a| a.action)
            .collect();
        assert!(
            actions.contains(&"index.add_folder".into())
                && actions.contains(&"index.remove_folder".into())
        );
    }

    #[test]
    fn vectors_round_trip() {
        let v = vec![0.25f32, -1.5, 3.0];
        assert_eq!(decode_vector(&encode_vector(&v)), v);
    }
}
