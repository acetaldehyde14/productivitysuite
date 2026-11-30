//! Writes parsed spreadsheet rows into the business tables.
//!
//! One import is one transaction: it all lands or none of it does. Rows
//! update existing records by SKU or customer code instead of making
//! duplicates, so importing a newer copy of the same sheet is safe.

use std::collections::HashMap;

use ps_core::import::{
    CustomerRecord, PriceRecord, ProductRecord, Record, RowProblem, SheetMapping, StockRecord,
};
use ps_core::{Customer, Error, Product, Result};
use serde::Serialize;
use specta::Type;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::audit::insert_audit;
use crate::business::{
    domain_of, set_stock_in, tier_id_for, write_customer, write_product, FREE_MAIL,
};
use crate::{db_err, now_ms, Actor, Db};

/// What an import did.
#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub products_created: u32,
    pub products_updated: u32,
    pub customers_created: u32,
    pub customers_updated: u32,
    pub stock_set: u32,
    pub prices_set: u32,
    pub tiers_created: u32,
    /// Rows that were left out, and why.
    pub problems: Vec<RowProblem>,
}

/// One sheet's records, ready to write.
pub struct SheetRecords {
    pub sheet: String,
    pub records: Vec<(u32, Record)>,
}

async fn product_id_by_sku(conn: &mut SqliteConnection, sku: &str) -> Result<Option<String>> {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT id FROM products WHERE sku = ? COLLATE NOCASE AND deleted_at IS NULL",
    )
    .bind(sku.trim())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(row.map(|r| r.0))
}

async fn load_product(conn: &mut SqliteConnection, id: &str) -> Result<Product> {
    let r: (String, String, String, String, i64, String, i64, bool) = sqlx::query_as(
        "SELECT sku, name, description, unit, price_cents, category, lead_time_days, active
         FROM products WHERE id = ?",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(Product {
        id: id.to_string(),
        sku: r.0,
        name: r.1,
        description: r.2,
        unit: r.3,
        price_cents: r.4,
        category: r.5,
        lead_time_days: r.6.clamp(0, u32::MAX as i64) as u32,
        active: r.7,
    })
}

struct Ctx<'a> {
    conn: &'a mut SqliteConnection,
    now: i64,
    reference: String,
    report: ImportReport,
    tiers: HashMap<String, String>,
}

impl Ctx<'_> {
    fn problem(&mut self, sheet: &str, row: u32, message: String) {
        self.report.problems.push(RowProblem {
            sheet: sheet.to_string(),
            row,
            message,
        });
    }

    async fn tier(&mut self, name: &str) -> Result<String> {
        let key = name.trim().to_lowercase();
        if let Some(id) = self.tiers.get(&key) {
            return Ok(id.clone());
        }
        let existed: Option<(String,)> =
            sqlx::query_as("SELECT id FROM price_tiers WHERE name = ?")
                .bind(name.trim())
                .fetch_optional(&mut *self.conn)
                .await
                .map_err(db_err)?;
        let id = match existed {
            Some((id,)) => id,
            None => {
                self.report.tiers_created += 1;
                tier_id_for(self.conn, name).await?
            }
        };
        self.tiers.insert(key, id.clone());
        Ok(id)
    }

    async fn product(&mut self, sheet: &str, row: u32, r: &ProductRecord) -> Result<()> {
        let existing = product_id_by_sku(self.conn, &r.sku).await?;
        let mut p = match &existing {
            Some(id) => load_product(self.conn, id).await?,
            None => Product::empty(),
        };
        p.sku = r.sku.clone();
        p.name = r.name.clone();
        if let Some(v) = &r.description {
            p.description = v.clone();
        }
        if let Some(v) = &r.unit {
            p.unit = v.clone();
        }
        if let Some(v) = r.price_cents {
            p.price_cents = v;
        }
        if let Some(v) = &r.category {
            p.category = v.clone();
        }
        if let Some(v) = r.lead_time_days {
            p.lead_time_days = v;
        }
        let p = match p.normalized() {
            Ok(p) => p,
            Err(e) => {
                self.problem(sheet, row, e.to_string());
                return Ok(());
            }
        };
        let id = write_product(self.conn, &p, self.now).await?;
        if existing.is_some() {
            self.report.products_updated += 1;
        } else {
            self.report.products_created += 1;
        }
        if let Some((loc, qty)) = &r.stock {
            set_stock_in(
                self.conn,
                &id,
                loc,
                *qty,
                "import",
                Some(&self.reference),
                self.now,
            )
            .await?;
            self.report.stock_set += 1;
        }
        Ok(())
    }

    async fn customer(&mut self, sheet: &str, row: u32, r: &CustomerRecord) -> Result<()> {
        // Match by code, then email, then exact name.
        let mut existing: Option<String> = None;
        if let Some(code) = &r.code {
            existing = sqlx::query_as::<_, (String,)>(
                "SELECT id FROM customers WHERE code = ? COLLATE NOCASE AND deleted_at IS NULL",
            )
            .bind(code)
            .fetch_optional(&mut *self.conn)
            .await
            .map_err(db_err)?
            .map(|r| r.0);
        }
        if existing.is_none() {
            if let Some(email) = &r.email {
                existing = sqlx::query_as::<_, (String,)>(
                    "SELECT id FROM customers WHERE email = ? AND deleted_at IS NULL",
                )
                .bind(email)
                .fetch_optional(&mut *self.conn)
                .await
                .map_err(db_err)?
                .map(|r| r.0);
            }
        }
        if existing.is_none() && r.code.is_none() && r.email.is_none() {
            existing = sqlx::query_as::<_, (String,)>(
                "SELECT id FROM customers WHERE deleted_at IS NULL
                 AND (name = ?1 COLLATE NOCASE OR company = ?1 COLLATE NOCASE) LIMIT 1",
            )
            .bind(&r.name)
            .fetch_optional(&mut *self.conn)
            .await
            .map_err(db_err)?
            .map(|r| r.0);
        }
        let mut c = match &existing {
            Some(id) => {
                let sql = "SELECT code, name, company, email, phone, domains, billing_address,
                    tax_id, payment_terms_days, price_tier_id, notes FROM customers WHERE id = ?";
                #[allow(clippy::type_complexity)]
                let row: (
                    Option<String>,
                    String,
                    String,
                    String,
                    String,
                    String,
                    String,
                    String,
                    i64,
                    Option<String>,
                    String,
                ) = sqlx::query_as(sql)
                    .bind(id)
                    .fetch_one(&mut *self.conn)
                    .await
                    .map_err(db_err)?;
                Customer {
                    id: id.clone(),
                    code: row.0.unwrap_or_default(),
                    name: row.1,
                    company: row.2,
                    email: row.3,
                    phone: row.4,
                    domains: serde_json::from_str(&row.5).unwrap_or_default(),
                    billing_address: row.6,
                    tax_id: row.7,
                    payment_terms_days: row.8.clamp(0, 365) as u32,
                    price_tier_id: row.9,
                    notes: row.10,
                }
            }
            None => Customer::empty(),
        };
        c.name = r.name.clone();
        let set = |dst: &mut String, v: &Option<String>| {
            if let Some(v) = v {
                *dst = v.clone();
            }
        };
        set(&mut c.code, &r.code);
        set(&mut c.company, &r.company);
        set(&mut c.email, &r.email);
        set(&mut c.phone, &r.phone);
        set(&mut c.billing_address, &r.address);
        set(&mut c.tax_id, &r.tax_id);
        if let Some(d) = r.payment_terms_days {
            c.payment_terms_days = d.min(365);
        }
        if let Some(d) = r.email.as_deref().and_then(domain_of) {
            if !FREE_MAIL.contains(&d.as_str()) && !c.domains.contains(&d) {
                c.domains.push(d);
            }
        }
        if let Some(t) = &r.tier {
            c.price_tier_id = Some(self.tier(t).await?);
        }
        let c = match c.normalized() {
            Ok(c) => c,
            Err(e) => {
                self.problem(sheet, row, e.to_string());
                return Ok(());
            }
        };
        match write_customer(self.conn, &c, self.now).await {
            Ok(_) => {}
            Err(Error::Invalid(msg)) => {
                self.problem(sheet, row, msg);
                return Ok(());
            }
            Err(e) => return Err(e),
        }
        if existing.is_some() {
            self.report.customers_updated += 1;
        } else {
            self.report.customers_created += 1;
        }
        Ok(())
    }

    async fn stock(&mut self, sheet: &str, row: u32, r: &StockRecord) -> Result<()> {
        let Some(id) = product_id_by_sku(self.conn, &r.sku).await? else {
            self.problem(sheet, row, format!("no product has the SKU {}", r.sku));
            return Ok(());
        };
        set_stock_in(
            self.conn,
            &id,
            &r.location,
            r.on_hand,
            "import",
            Some(&self.reference),
            self.now,
        )
        .await?;
        self.report.stock_set += 1;
        Ok(())
    }

    async fn price(&mut self, sheet: &str, row: u32, r: &PriceRecord) -> Result<()> {
        let Some(id) = product_id_by_sku(self.conn, &r.sku).await? else {
            self.problem(sheet, row, format!("no product has the SKU {}", r.sku));
            return Ok(());
        };
        let tier = match &r.tier {
            Some(t) => Some(self.tier(t).await?),
            None => None,
        };
        if tier.is_none() && r.min_qty <= 1 {
            // A plain price for everyone is the list price.
            sqlx::query("UPDATE products SET price_cents = ?, updated_at = ? WHERE id = ?")
                .bind(r.price_cents)
                .bind(self.now)
                .bind(&id)
                .execute(&mut *self.conn)
                .await
                .map_err(db_err)?;
        } else {
            // Replace the imported rule with the same key, keep manual ones.
            sqlx::query(
                "DELETE FROM price_rules WHERE source = 'import' AND product_id = ?
                 AND tier_id IS ? AND min_qty = ?",
            )
            .bind(&id)
            .bind(&tier)
            .bind(r.min_qty)
            .execute(&mut *self.conn)
            .await
            .map_err(db_err)?;
            sqlx::query(
                "INSERT INTO price_rules (id, tier_id, product_id, category, min_qty,
                    unit_price_cents, percent_off_bp, note, source, created_at, updated_at)
                 VALUES (?, ?, ?, NULL, ?, ?, NULL, '', 'import', ?, ?)",
            )
            .bind(Uuid::now_v7().to_string())
            .bind(&tier)
            .bind(&id)
            .bind(r.min_qty)
            .bind(r.price_cents)
            .bind(self.now)
            .bind(self.now)
            .execute(&mut *self.conn)
            .await
            .map_err(db_err)?;
        }
        self.report.prices_set += 1;
        Ok(())
    }
}

impl Db {
    /// Imports parsed rows from one file, in one transaction, and audits it.
    /// Sheets are written in order: customers and products first, then
    /// stock and prices, so a price list can refer to products added by an
    /// earlier sheet in the same file.
    pub async fn apply_import(
        &self,
        file_name: &str,
        mut sheets: Vec<SheetRecords>,
    ) -> Result<ImportReport> {
        let order = |r: &Record| match r {
            Record::Customer(_) => 0,
            Record::Product(_) => 1,
            Record::Stock(_) => 2,
            Record::Price(_) => 3,
        };
        sheets.sort_by_key(|s| s.records.first().map(|r| order(&r.1)).unwrap_or(9));
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let mut ctx = Ctx {
            conn: &mut tx,
            now: now_ms(),
            reference: file_name.to_string(),
            report: ImportReport::default(),
            tiers: HashMap::new(),
        };
        for s in &sheets {
            for (row, rec) in &s.records {
                match rec {
                    Record::Product(r) => ctx.product(&s.sheet, *row, r).await?,
                    Record::Customer(r) => ctx.customer(&s.sheet, *row, r).await?,
                    Record::Stock(r) => ctx.stock(&s.sheet, *row, r).await?,
                    Record::Price(r) => ctx.price(&s.sheet, *row, r).await?,
                }
            }
        }
        let report = ctx.report;
        insert_audit(
            &mut *tx,
            Actor::User,
            "import.apply",
            Some(file_name),
            Some(serde_json::json!({
                "productsCreated": report.products_created,
                "productsUpdated": report.products_updated,
                "customersCreated": report.customers_created,
                "customersUpdated": report.customers_updated,
                "stockSet": report.stock_set,
                "pricesSet": report.prices_set,
                "problems": report.problems.len(),
            })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(report)
    }

    /// The mapping the user confirmed last time for this sheet layout.
    pub async fn saved_mapping(&self, fingerprint: &str) -> Result<Option<SheetMapping>> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT mapping_json FROM import_mappings WHERE fingerprint = ?")
                .bind(fingerprint)
                .fetch_optional(self.pool())
                .await
                .map_err(db_err)?;
        Ok(row.and_then(|r| serde_json::from_str(&r.0).ok()))
    }

    pub async fn save_mapping(
        &self,
        fingerprint: &str,
        file_name: &str,
        mapping: &SheetMapping,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO import_mappings (fingerprint, file_name, mapping_json, updated_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT (fingerprint) DO UPDATE SET file_name = excluded.file_name,
                mapping_json = excluded.mapping_json, updated_at = excluded.updated_at",
        )
        .bind(fingerprint)
        .bind(file_name)
        .bind(serde_json::to_string(mapping)?)
        .bind(now_ms())
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ps_core::import::{parse_rows, Field, SheetKind};

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn sheet(
        name: &str,
        kind: SheetKind,
        cols: Vec<Option<Field>>,
        rows: Vec<Vec<String>>,
    ) -> SheetRecords {
        let m = SheetMapping {
            sheet: name.into(),
            kind,
            columns: cols,
            prices_include_gst: false,
        };
        SheetRecords {
            sheet: name.into(),
            records: parse_rows(&m, &rows, 2, 900).unwrap().records,
        }
    }

    #[tokio::test]
    async fn imports_then_reimports_without_duplicates() {
        let db = Db::open_in_memory().await.unwrap();
        let products = || {
            sheet(
                "Products",
                SheetKind::Products,
                vec![
                    Some(Field::Sku),
                    Some(Field::Name),
                    Some(Field::Price),
                    Some(Field::StockQty),
                ],
                vec![
                    s(&["BLT-M8", "M8 bolt", "1.00", "500"]),
                    s(&["NUT-M8", "M8 nut", "0.20", "0"]),
                ],
            )
        };
        let prices = sheet(
            "Trade prices",
            SheetKind::Prices,
            vec![
                Some(Field::Sku),
                Some(Field::Tier),
                Some(Field::MinQty),
                Some(Field::Price),
            ],
            vec![
                s(&["BLT-M8", "Trade", "100", "0.80"]),
                s(&["XXX", "Trade", "", "1"]),
            ],
        );
        let customers = sheet(
            "Customers",
            SheetKind::Customers,
            vec![
                Some(Field::CustomerCode),
                Some(Field::Company),
                Some(Field::Email),
                Some(Field::Tier),
            ],
            vec![
                s(&["C1", "Acme", "buy@acme.sg", "Trade"]),
                s(&["C2", "Solo", "me@gmail.com", ""]),
            ],
        );
        // Prices come first in the list but are written after products.
        let r = db
            .apply_import("book.xlsx", vec![prices, products(), customers])
            .await
            .unwrap();
        assert_eq!(
            (
                r.products_created,
                r.customers_created,
                r.stock_set,
                r.prices_set
            ),
            (2, 2, 2, 1)
        );
        assert_eq!(r.tiers_created, 1);
        assert_eq!(r.problems.len(), 1);
        assert!(r.problems[0].message.contains("XXX"));

        let acme = db
            .customer_for_address("ops@acme.sg")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(acme.tier_name.as_deref(), Some("Trade"));
        assert!(
            db.customer_for_address("x@gmail.com")
                .await
                .unwrap()
                .is_none(),
            "free mail is not a domain"
        );

        let bolt = db
            .products(&crate::ProductQuery {
                search: Some("BLT".into()),
                category: None,
                include_inactive: false,
                out_of_stock: false,
                limit: 5,
                offset: 0,
            })
            .await
            .unwrap()
            .remove(0);
        assert_eq!(bolt.on_hand, 500);
        let q = db
            .price(&bolt.product.id, Some(&acme.customer.id), 150, now_ms())
            .await
            .unwrap();
        assert_eq!(q.unit_price_cents, 80);

        // Import again with a changed name: updates, no duplicates.
        let mut again = products();
        if let Record::Product(p) = &mut again.records[0].1 {
            p.name = "M8 hex bolt".into();
        }
        let r = db.apply_import("book.xlsx", vec![again]).await.unwrap();
        assert_eq!((r.products_created, r.products_updated), (0, 2));
        assert_eq!(
            db.product(&bolt.product.id).await.unwrap().product.name,
            "M8 hex bolt"
        );
        assert_eq!(db.business_counts().await.unwrap().products, 2);
        assert!(db
            .recent_audit(10)
            .await
            .unwrap()
            .iter()
            .any(|a| a.action == "import.apply"));
    }

    #[tokio::test]
    async fn plain_price_list_sets_list_price_and_rules_replace() {
        let db = Db::open_in_memory().await.unwrap();
        let p = db
            .save_product(&crate::business::tests::product("A", 100))
            .await
            .unwrap();
        let list = sheet(
            "P",
            SheetKind::Prices,
            vec![Some(Field::Sku), Some(Field::Price)],
            vec![s(&["a", "2.50"])],
        );
        db.apply_import("p.csv", vec![list]).await.unwrap();
        assert_eq!(db.product(&p.id).await.unwrap().product.price_cents, 250);

        for price in ["2.00", "1.90"] {
            let b = sheet(
                "P",
                SheetKind::Prices,
                vec![Some(Field::Sku), Some(Field::MinQty), Some(Field::Price)],
                vec![s(&["A", "50", price])],
            );
            db.apply_import("p.csv", vec![b]).await.unwrap();
        }
        let rules = db.price_rules(Some(&p.id)).await.unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].unit_price_cents, Some(190));
    }

    #[tokio::test]
    async fn mappings_are_saved_by_fingerprint() {
        let db = Db::open_in_memory().await.unwrap();
        assert!(db.saved_mapping("fp").await.unwrap().is_none());
        let m = SheetMapping {
            sheet: "S".into(),
            kind: SheetKind::Stock,
            columns: vec![Some(Field::Sku), Some(Field::StockQty)],
            prices_include_gst: false,
        };
        db.save_mapping("fp", "a.xlsx", &m).await.unwrap();
        db.save_mapping("fp", "b.xlsx", &m).await.unwrap();
        assert_eq!(db.saved_mapping("fp").await.unwrap(), Some(m));
    }
}
