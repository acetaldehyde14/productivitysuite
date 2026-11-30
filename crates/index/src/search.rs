//! Hybrid search: keyword (SQLite FTS5, BM25) plus meaning (vectors),
//! merged with reciprocal rank fusion. Results that score well in both
//! lists rise to the top.
//!
//! Search finds context only. Prices and stock always come from the
//! database, never from a matched file.

use std::collections::HashMap;

use ps_core::Result;
use ps_store::{ChunkHit, Db, ProductRow};
use serde::Serialize;
use specta::Type;

use crate::embed::{cosine, Embedder};

/// Candidates taken from each list before merging.
const CANDIDATES: usize = 30;
/// The usual constant for reciprocal rank fusion.
const RRF_K: f32 = 60.0;
/// Vector matches below this are noise.
const MIN_SIMILARITY: f32 = 0.12;

/// Merges ranked lists of ids. Earlier in a list is better.
pub fn rrf<T: Clone + Eq + std::hash::Hash>(lists: &[Vec<T>]) -> Vec<T> {
    let mut score: HashMap<T, f32> = HashMap::new();
    let mut first_seen: Vec<T> = Vec::new();
    for list in lists {
        for (rank, id) in list.iter().enumerate() {
            let e = score.entry(id.clone()).or_insert_with(|| {
                first_seen.push(id.clone());
                0.0
            });
            *e += 1.0 / (RRF_K + rank as f32 + 1.0);
        }
    }
    let mut out = first_seen;
    out.sort_by(|a, b| score[b].total_cmp(&score[a]));
    out
}

fn top_by_vector<T: Clone>(query: &[f32], items: &[(T, Vec<f32>)], n: usize) -> Vec<T> {
    let mut scored: Vec<(f32, &T)> = items
        .iter()
        .map(|(id, v)| (cosine(query, v), id))
        .filter(|(s, _)| *s >= MIN_SIMILARITY)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored
        .into_iter()
        .take(n)
        .map(|(_, id)| id.clone())
        .collect()
}

/// Products for free text such as "stainless M8 bolt 40mm". An exact SKU
/// match always comes first.
pub async fn search_products(
    db: &Db,
    embedder: &dyn Embedder,
    text: &str,
    limit: usize,
) -> Result<Vec<ProductRow>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(vec![]);
    }
    let keyword = db.search_products_fts(text, CANDIDATES as u32).await?;
    let texts = db.product_texts().await?;
    let q = embedder.embed(text);
    let vectors: Vec<(String, Vec<f32>)> = texts
        .iter()
        .map(|(id, t)| (id.clone(), embedder.embed(t)))
        .collect();
    let meaning = top_by_vector(&q, &vectors, CANDIDATES);
    let exact: Vec<String> = texts
        .iter()
        .filter(|(_, t)| {
            t.split(' ')
                .next()
                .is_some_and(|sku| sku.eq_ignore_ascii_case(text))
        })
        .map(|(id, _)| id.clone())
        .collect();
    let mut ids = exact.clone();
    ids.extend(
        rrf(&[keyword, meaning])
            .into_iter()
            .filter(|id| !exact.contains(id)),
    );
    ids.truncate(limit);
    db.products_by_ids(&ids).await
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileHit {
    #[serde(flatten)]
    pub chunk: ChunkHit,
    /// A short piece of the chunk around the first matching word.
    pub snippet: String,
}

fn snippet(text: &str, query: &str, max: usize) -> String {
    let lower = text.to_lowercase();
    let at = crate::embed::words(query)
        .filter(|w| w.len() > 1)
        .filter_map(|w| lower.find(&w))
        .min()
        .unwrap_or(0);
    // Start a little before the match, on a char boundary.
    let mut start = at.saturating_sub(60).min(text.len());
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let s: String = text[start..].chars().take(max).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = if start > 0 { format!("…{s}") } else { s };
    if text[start..].chars().count() > max {
        out.push('…');
    }
    out
}

/// Chunks from indexed files, best first, at most `per_file` from one file.
pub async fn search_files(
    db: &Db,
    embedder: &dyn Embedder,
    text: &str,
    limit: usize,
    per_file: usize,
) -> Result<Vec<FileHit>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(vec![]);
    }
    let keyword = db.search_chunks_fts(text, CANDIDATES as u32).await?;
    let vectors = db.chunk_vectors(embedder.model()).await?;
    let meaning = top_by_vector(&embedder.embed(text), &vectors, CANDIDATES);
    let ranked = rrf(&[keyword, meaning]);
    let chunks = db.chunks_by_ids(&ranked).await?;
    let mut per: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for c in chunks {
        let n = per.entry(c.document_id.clone()).or_default();
        if *n >= per_file {
            continue;
        }
        *n += 1;
        let snippet = snippet(&c.text, text, 220);
        out.push(FileHit { chunk: c, snippet });
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::HashEmbedder;
    use ps_core::Product;

    #[test]
    fn rrf_rewards_agreement() {
        let a = vec!["x", "y", "z"];
        let b = vec!["y", "w"];
        let merged = rrf(&[a, b]);
        assert_eq!(merged[0], "y");
        assert_eq!(merged.len(), 4);
        assert!(rrf::<&str>(&[]).is_empty());
    }

    #[test]
    fn snippets_center_on_the_match() {
        let text = format!(
            "{} the bolt is here {}",
            "word ".repeat(40),
            "tail ".repeat(80)
        );
        let s = snippet(&text, "bolt", 100);
        assert!(s.starts_with('…') && s.ends_with('…') && s.contains("bolt"));
        assert_eq!(snippet("short", "zzz", 100), "short");
    }

    #[tokio::test]
    async fn finds_products_by_words_typos_and_sku() {
        let db = Db::open_in_memory().await.unwrap();
        for (sku, name, desc) in [
            ("BLT-M8-40-SS", "Hex bolt M8 x 40mm", "Stainless steel A2"),
            ("BLT-M10-50", "Hex bolt M10 x 50mm", "Zinc plated"),
            ("NUT-M8", "Hex nut M8", "Stainless steel"),
            ("TAPE-24", "Packing tape", "24mm brown"),
        ] {
            db.save_product(&Product {
                sku: sku.into(),
                name: name.into(),
                description: desc.into(),
                ..Product::empty()
            })
            .await
            .unwrap();
        }
        let e = HashEmbedder;
        let hits = search_products(&db, &e, "stainless M8 bolts 40mm", 3)
            .await
            .unwrap();
        assert_eq!(hits[0].product.sku, "BLT-M8-40-SS");
        // A typo still finds it through the vectors.
        let hits = search_products(&db, &e, "stainles bolt", 3).await.unwrap();
        assert_eq!(hits[0].product.sku, "BLT-M8-40-SS");
        let hits = search_products(&db, &e, "nut-m8", 3).await.unwrap();
        assert_eq!(hits[0].product.sku, "NUT-M8");
        assert!(search_products(&db, &e, "  ", 3).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn finds_file_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(
            root.join("terms.txt"),
            "Delivery within 5 working days. Payment 30 days net.",
        )
        .unwrap();
        std::fs::write(root.join("bolts.md"), "Our stainless bolts meet DIN 933.").unwrap();
        let db = Db::open_in_memory().await.unwrap();
        let id = db.add_index_root(&root.to_string_lossy()).await.unwrap();
        let r = db.index_root(&id).await.unwrap();
        crate::scan::scan_root(&db, &r, std::sync::Arc::new(HashEmbedder))
            .await
            .unwrap();

        let hits = search_files(&db, &HashEmbedder, "delivery days", 5, 1)
            .await
            .unwrap();
        assert_eq!(hits[0].chunk.name, "terms.txt");
        assert!(hits[0].snippet.contains("Delivery"));
        let hits = search_files(&db, &HashEmbedder, "stainles bolt", 5, 1)
            .await
            .unwrap();
        assert_eq!(hits[0].chunk.name, "bolts.md");
    }
}
