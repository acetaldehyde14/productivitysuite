//! Looks things up in the user's own data, and asks the user when it
//! cannot find them.
//!
//! The order is fixed: the product list first (prices worked out in Rust
//! by the price rules), then answers the user gave before, then the
//! indexed folders and drives. A passage from a file is only a hint: it
//! goes to the user with the question, never into a reply as a price.

use ps_core::{AnswerFact, FileHint, Lookup, LookupKind, ProductFact, Result};
use ps_index::embed::cosine;
use ps_index::{search_files, search_products, Embedder};
use ps_store::{Db, ProductRow};

use crate::one_line;

/// How close the words must be before a product counts as the one asked
/// for. Below this, the user is asked instead of guessing.
pub const MATCH_SCORE: f32 = 0.45;
/// File passages shown with a question.
const FILE_HINTS: usize = 3;

/// What to look up.
#[derive(Debug, Clone)]
pub struct LookupRequest<'a> {
    pub kind: LookupKind,
    /// In the sender's words, such as "200 pcs M8 stainless bolts".
    pub item: &'a str,
    /// The question to ask the user if nothing is found. A plain one is
    /// made up when empty.
    pub question: &'a str,
    pub qty: i64,
    /// Prices follow this customer's tier.
    pub customer_id: Option<&'a str>,
    /// The message that led here, linked on any question.
    pub message_id: Option<&'a str>,
    /// Ask the user when nothing is found.
    pub ask: bool,
}

fn product_text(p: &ProductRow) -> String {
    let p = &p.product;
    format!("{} {} {} {}", p.sku, p.name, p.description, p.category)
}

/// Words in `item` that could be a SKU, compared without case.
fn sku_tokens(item: &str) -> Vec<String> {
    item.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | ':' | '"'))
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|t| t.len() >= 2)
        .map(str::to_lowercase)
        .collect()
}

/// The product the item names, if one matches well enough. An exact SKU
/// in the text always wins.
pub async fn match_product(
    db: &Db,
    embedder: &dyn Embedder,
    item: &str,
) -> Result<Option<ProductRow>> {
    let hits = search_products(db, embedder, item, 5).await?;
    let tokens = sku_tokens(item);
    if let Some(p) = hits
        .iter()
        .find(|p| tokens.contains(&p.product.sku.to_lowercase()))
    {
        return Ok(Some(p.clone()));
    }
    let q = embedder.embed(item);
    let best = hits
        .into_iter()
        .map(|p| (cosine(&q, &embedder.embed(&product_text(&p))), p))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    Ok(best.filter(|(s, _)| *s >= MATCH_SCORE).map(|(_, p)| p))
}

fn default_question(kind: LookupKind, item: &str, qty: i64) -> String {
    match kind {
        LookupKind::Price if qty > 1 => {
            format!("What price should I quote for \"{item}\" ({qty} units)?")
        }
        LookupKind::Price => format!("What price should I quote for \"{item}\"?"),
        LookupKind::Info => format!("What should I tell the customer about \"{item}\"?"),
    }
}

/// Looks one thing up. See the module notes for the order.
pub async fn lookup(db: &Db, embedder: &dyn Embedder, req: &LookupRequest<'_>) -> Result<Lookup> {
    let item = one_line(req.item, 160);
    let qty = req.qty.clamp(1, 1_000_000);
    let mut out = Lookup {
        kind: req.kind,
        item: item.clone(),
        qty,
        product: None,
        answer: None,
        files: vec![],
        question_id: None,
    };
    if item.is_empty() {
        return Ok(out);
    }

    if req.kind == LookupKind::Price {
        if let Some(p) = match_product(db, embedder, &item).await? {
            let quote = db
                .price(&p.product.id, req.customer_id, qty, ps_store::now_ms())
                .await?;
            out.product = Some(ProductFact {
                product_id: p.product.id.clone(),
                sku: p.product.sku.clone(),
                name: p.product.name.clone(),
                unit: p.product.unit.clone(),
                qty,
                unit_price_cents: quote.unit_price_cents,
                line_total_cents: quote.line_total_cents,
                explanation: quote.explanation,
                available: p.available,
                lead_time_days: p.product.lead_time_days,
            });
            return Ok(out);
        }
    }

    if let Some(q) = db.answer_for(req.kind, &item).await? {
        if let (Some(answer), Some(at)) = (q.answer.clone(), q.answered_at) {
            out.answer = Some(AnswerFact {
                question_id: q.id,
                question: q.question,
                answer,
                answered_at: at,
            });
            return Ok(out);
        }
    }

    out.files = search_files(db, embedder, &item, FILE_HINTS, 1)
        .await?
        .into_iter()
        .map(|h| FileHint {
            document_id: h.chunk.document_id,
            name: h.chunk.name,
            snippet: h.snippet,
        })
        .collect();

    if req.ask {
        let question = match one_line(req.question, 240) {
            q if q.is_empty() => default_question(req.kind, &item, qty),
            q => q,
        };
        let q = db
            .ask_question(req.kind, &item, &question, req.message_id, &out.files)
            .await?;
        out.question_id = Some(q.id);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ps_core::Product;
    use ps_index::HashEmbedder;

    async fn db_with_products() -> Db {
        let db = Db::open_in_memory().await.unwrap();
        for (sku, name, desc, cents) in [
            (
                "BLT-M8-40-SS",
                "Hex bolt M8 x 40mm",
                "Stainless steel A2",
                45,
            ),
            ("BLT-M10-50", "Hex bolt M10 x 50mm", "Zinc plated", 60),
            (
                "PMP-200",
                "Centrifugal pump 200W",
                "Cast iron housing",
                14_500,
            ),
            ("TAPE-24", "Packing tape", "24mm brown", 250),
        ] {
            db.save_product(&Product {
                sku: sku.into(),
                name: name.into(),
                description: desc.into(),
                price_cents: cents,
                lead_time_days: 3,
                ..Product::empty()
            })
            .await
            .unwrap();
        }
        db
    }

    fn req(kind: LookupKind, item: &str, qty: i64) -> LookupRequest<'_> {
        LookupRequest {
            kind,
            item,
            question: "",
            qty,
            customer_id: None,
            message_id: None,
            ask: true,
        }
    }

    #[tokio::test]
    async fn matches_products_by_sku_and_words() {
        let db = db_with_products().await;
        let e = HashEmbedder;
        let m = |t: &'static str| {
            let db = db.clone();
            async move { match_product(&db, &HashEmbedder, t).await.unwrap() }
        };
        assert_eq!(
            m("please quote pmp-200 x5").await.unwrap().product.sku,
            "PMP-200"
        );
        assert_eq!(
            m("stainless M8 bolts 40mm").await.unwrap().product.sku,
            "BLT-M8-40-SS"
        );
        assert_eq!(
            m("200W centrifugal pump").await.unwrap().product.sku,
            "PMP-200"
        );
        assert!(m("forklift rental").await.is_none());
        assert!(m("office chairs").await.is_none());
        let _ = e;
    }

    #[tokio::test]
    async fn prices_come_from_rust() {
        let db = db_with_products().await;
        let l = lookup(
            &db,
            &HashEmbedder,
            &req(LookupKind::Price, "PMP-200 pumps", 3),
        )
        .await
        .unwrap();
        let p = l.product.unwrap();
        assert_eq!((p.unit_price_cents, p.line_total_cents), (14_500, 43_500));
        assert_eq!(p.lead_time_days, 3);
        assert!(l.question_id.is_none());
    }

    #[tokio::test]
    async fn asks_when_nothing_is_found_then_uses_the_answer() {
        let db = db_with_products().await;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(
            root.join("old price list.txt"),
            "Forklift rental per day 380.00 including operator",
        )
        .unwrap();
        let id = db.add_index_root(&root.to_string_lossy()).await.unwrap();
        let r = db.index_root(&id).await.unwrap();
        ps_index::scan_root(&db, &r, std::sync::Arc::new(HashEmbedder))
            .await
            .unwrap();

        let l = lookup(
            &db,
            &HashEmbedder,
            &req(LookupKind::Price, "forklift rental", 2),
        )
        .await
        .unwrap();
        assert!(!l.found());
        assert_eq!(l.files[0].name, "old price list.txt");
        let qid = l.question_id.unwrap();
        let q = db.question(&qid).await.unwrap();
        assert_eq!(
            q.question,
            "What price should I quote for \"forklift rental\" (2 units)?"
        );
        assert_eq!(q.hints.len(), 1);

        // Asking again does not make a second question.
        let again = lookup(
            &db,
            &HashEmbedder,
            &req(LookupKind::Price, "Forklift rental", 1),
        )
        .await
        .unwrap();
        assert_eq!(again.question_id.as_deref(), Some(qid.as_str()));

        db.answer_question(&qid, "S$380 a day with operator")
            .await
            .unwrap();
        let l = lookup(
            &db,
            &HashEmbedder,
            &req(LookupKind::Price, "forklift rental", 1),
        )
        .await
        .unwrap();
        assert!(l.found());
        assert_eq!(l.answer.unwrap().answer, "S$380 a day with operator");
        assert!(l.question_id.is_none());
    }

    #[tokio::test]
    async fn no_question_when_not_asked() {
        let db = db_with_products().await;
        let l = lookup(
            &db,
            &HashEmbedder,
            &LookupRequest {
                ask: false,
                ..req(LookupKind::Info, "delivery to Tuas", 1)
            },
        )
        .await
        .unwrap();
        assert!(l.question_id.is_none());
        assert_eq!(db.review_counts().await.unwrap().open_questions, 0);
        let empty = lookup(&db, &HashEmbedder, &req(LookupKind::Price, "  ", 1))
            .await
            .unwrap();
        assert!(empty.question_id.is_none());
    }
}
