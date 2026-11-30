//! Customers, products, stock, price tiers and price rules.
//!
//! Every write that a person makes is recorded in the audit log in the
//! same transaction. Prices are integer cents.

use ps_core::pricing::{price_for, PriceQuote, PricedProduct};
use ps_core::{Customer, Error, PriceRule, PriceTier, Product, Result, StockLevel};
use serde::{Deserialize, Serialize};
use specta::Type;
use sqlx::{QueryBuilder, Sqlite, SqliteConnection};
use uuid::Uuid;

use crate::audit::insert_audit;
use crate::{db_err, like_pattern, now_ms, Actor, Db};

/// Free mail providers. An address there says nothing about the company,
/// so imports never turn these into customer domains.
pub const FREE_MAIL: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "yahoo.com",
    "yahoo.com.sg",
    "hotmail.com",
    "outlook.com",
    "live.com",
    "icloud.com",
    "me.com",
    "singnet.com.sg",
    "starhub.net.sg",
    "pacific.net.sg",
    "protonmail.com",
    "proton.me",
    "qq.com",
    "163.com",
];

pub fn domain_of(addr: &str) -> Option<String> {
    let (_, d) = addr.trim().rsplit_once('@')?;
    let d = d.trim().trim_end_matches('>').to_lowercase();
    (!d.is_empty()).then_some(d)
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CustomerRow {
    #[serde(flatten)]
    pub customer: Customer,
    pub tier_name: Option<String>,
    #[specta(type = f64)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProductQuery {
    /// Matches SKU, name and category.
    pub search: Option<String>,
    pub category: Option<String>,
    pub include_inactive: bool,
    /// Only products with no stock left.
    pub out_of_stock: bool,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProductRow {
    #[serde(flatten)]
    pub product: Product,
    #[specta(type = f64)]
    pub on_hand: i64,
    #[specta(type = f64)]
    pub reserved: i64,
    /// On hand less reserved, over all locations.
    #[specta(type = f64)]
    pub available: i64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StockMovement {
    pub id: String,
    pub location: String,
    #[specta(type = f64)]
    pub change: i64,
    pub reason: String,
    pub reference: Option<String>,
    #[specta(type = f64)]
    pub at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BusinessCounts {
    pub customers: u32,
    pub products: u32,
    pub out_of_stock: u32,
    pub price_rules: u32,
}

#[derive(sqlx::FromRow)]
struct CustomerDbRow {
    id: String,
    code: Option<String>,
    name: String,
    company: String,
    email: String,
    phone: String,
    domains: String,
    billing_address: String,
    tax_id: String,
    payment_terms_days: i64,
    price_tier_id: Option<String>,
    notes: String,
    updated_at: i64,
    tier_name: Option<String>,
}

impl CustomerDbRow {
    fn into_row(self) -> CustomerRow {
        CustomerRow {
            customer: Customer {
                id: self.id,
                code: self.code.unwrap_or_default(),
                name: self.name,
                company: self.company,
                email: self.email,
                phone: self.phone,
                domains: serde_json::from_str(&self.domains).unwrap_or_default(),
                billing_address: self.billing_address,
                tax_id: self.tax_id,
                payment_terms_days: self.payment_terms_days.clamp(0, 365) as u32,
                price_tier_id: self.price_tier_id,
                notes: self.notes,
            },
            tier_name: self.tier_name,
            updated_at: self.updated_at,
        }
    }
}

const CUSTOMER_COLS: &str = "c.id, c.code, c.name, c.company, c.email, c.phone, c.domains,
    c.billing_address, c.tax_id, c.payment_terms_days, c.price_tier_id, c.notes, c.updated_at,
    t.name AS tier_name";

#[derive(sqlx::FromRow)]
struct ProductDbRow {
    id: String,
    sku: String,
    name: String,
    description: String,
    unit: String,
    price_cents: i64,
    category: String,
    lead_time_days: i64,
    active: bool,
    on_hand: i64,
    reserved: i64,
}

impl From<ProductDbRow> for ProductRow {
    fn from(r: ProductDbRow) -> Self {
        ProductRow {
            product: Product {
                id: r.id,
                sku: r.sku,
                name: r.name,
                description: r.description,
                unit: r.unit,
                price_cents: r.price_cents,
                category: r.category,
                lead_time_days: r.lead_time_days.clamp(0, u32::MAX as i64) as u32,
                active: r.active,
            },
            on_hand: r.on_hand,
            reserved: r.reserved,
            available: r.on_hand - r.reserved,
        }
    }
}

const PRODUCT_COLS: &str = "p.id, p.sku, p.name, p.description, p.unit, p.price_cents, p.category,
    p.lead_time_days, p.active,
    COALESCE((SELECT SUM(on_hand) FROM stock_levels s WHERE s.product_id = p.id), 0) AS on_hand,
    COALESCE((SELECT SUM(reserved) FROM stock_levels s WHERE s.product_id = p.id), 0) AS reserved";

#[derive(sqlx::FromRow)]
struct RuleRow {
    id: String,
    tier_id: Option<String>,
    product_id: Option<String>,
    category: Option<String>,
    min_qty: i64,
    unit_price_cents: Option<i64>,
    percent_off_bp: Option<i64>,
    valid_from: Option<i64>,
    valid_to: Option<i64>,
    note: String,
}

impl From<RuleRow> for PriceRule {
    fn from(r: RuleRow) -> Self {
        PriceRule {
            id: r.id,
            tier_id: r.tier_id,
            product_id: r.product_id,
            category: r.category,
            min_qty: r.min_qty,
            unit_price_cents: r.unit_price_cents,
            percent_off_bp: r.percent_off_bp.map(|b| b.clamp(0, 10_000) as u32),
            valid_from: r.valid_from,
            valid_to: r.valid_to,
            note: r.note,
        }
    }
}

const RULE_COLS: &str = "id, tier_id, product_id, category, min_qty, unit_price_cents,
    percent_off_bp, valid_from, valid_to, note";

/// Maps a unique index failure to a message a person can act on.
fn unique_err(e: sqlx::Error, what: &str) -> Error {
    if let sqlx::Error::Database(d) = &e {
        if d.is_unique_violation() {
            return Error::Invalid(what.to_string());
        }
    }
    db_err(e)
}

pub(crate) async fn write_customer(
    conn: &mut SqliteConnection,
    c: &Customer,
    now: i64,
) -> Result<String> {
    let id = if c.id.is_empty() {
        Uuid::now_v7().to_string()
    } else {
        c.id.clone()
    };
    let code = (!c.code.is_empty()).then_some(c.code.as_str());
    let domains = serde_json::to_string(&c.domains)?;
    let dup = || format!("another customer already uses the code {}", c.code);
    let res = sqlx::query(
        "UPDATE customers SET code = ?, name = ?, company = ?, email = ?, phone = ?, domains = ?,
            billing_address = ?, tax_id = ?, payment_terms_days = ?, price_tier_id = ?, notes = ?,
            updated_at = ?
         WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(code)
    .bind(&c.name)
    .bind(&c.company)
    .bind(&c.email)
    .bind(&c.phone)
    .bind(&domains)
    .bind(&c.billing_address)
    .bind(&c.tax_id)
    .bind(c.payment_terms_days as i64)
    .bind(&c.price_tier_id)
    .bind(&c.notes)
    .bind(now)
    .bind(&id)
    .execute(&mut *conn)
    .await
    .map_err(|e| unique_err(e, &dup()))?;
    if res.rows_affected() == 0 {
        if !c.id.is_empty() {
            return Err(Error::NotFound(format!("customer {}", c.id)));
        }
        sqlx::query(
            "INSERT INTO customers (id, code, name, company, email, phone, domains, billing_address,
                tax_id, payment_terms_days, price_tier_id, notes, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(code)
        .bind(&c.name)
        .bind(&c.company)
        .bind(&c.email)
        .bind(&c.phone)
        .bind(&domains)
        .bind(&c.billing_address)
        .bind(&c.tax_id)
        .bind(c.payment_terms_days as i64)
        .bind(&c.price_tier_id)
        .bind(&c.notes)
        .bind(now)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(|e| unique_err(e, &dup()))?;
    }
    sqlx::query("DELETE FROM customer_domains WHERE customer_id = ?")
        .bind(&id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    for d in &c.domains {
        sqlx::query("INSERT OR IGNORE INTO customer_domains (customer_id, domain) VALUES (?, ?)")
            .bind(&id)
            .bind(d)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
    }
    Ok(id)
}

pub(crate) async fn write_product(
    conn: &mut SqliteConnection,
    p: &Product,
    now: i64,
) -> Result<String> {
    let id = if p.id.is_empty() {
        Uuid::now_v7().to_string()
    } else {
        p.id.clone()
    };
    let dup = || format!("another product already uses the SKU {}", p.sku);
    let res = sqlx::query(
        "UPDATE products SET sku = ?, name = ?, description = ?, unit = ?, price_cents = ?,
            category = ?, lead_time_days = ?, active = ?, updated_at = ?
         WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(&p.sku)
    .bind(&p.name)
    .bind(&p.description)
    .bind(&p.unit)
    .bind(p.price_cents)
    .bind(&p.category)
    .bind(p.lead_time_days as i64)
    .bind(p.active)
    .bind(now)
    .bind(&id)
    .execute(&mut *conn)
    .await
    .map_err(|e| unique_err(e, &dup()))?;
    if res.rows_affected() == 0 {
        if !p.id.is_empty() {
            return Err(Error::NotFound(format!("product {}", p.id)));
        }
        sqlx::query(
            "INSERT INTO products (id, sku, name, description, unit, price_cents, category,
                lead_time_days, active, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&p.sku)
        .bind(&p.name)
        .bind(&p.description)
        .bind(&p.unit)
        .bind(p.price_cents)
        .bind(&p.category)
        .bind(p.lead_time_days as i64)
        .bind(p.active)
        .bind(now)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(|e| unique_err(e, &dup()))?;
    }
    Ok(id)
}

/// Sets stock at a location to `on_hand` and records the difference as a
/// movement. Returns the change.
pub(crate) async fn set_stock_in(
    conn: &mut SqliteConnection,
    product_id: &str,
    location: &str,
    on_hand: i64,
    reason: &str,
    reference: Option<&str>,
    now: i64,
) -> Result<i64> {
    let before: Option<(i64,)> =
        sqlx::query_as("SELECT on_hand FROM stock_levels WHERE product_id = ? AND location = ?")
            .bind(product_id)
            .bind(location)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    let change = on_hand - before.map(|b| b.0).unwrap_or(0);
    sqlx::query(
        "INSERT INTO stock_levels (product_id, location, on_hand, reserved, updated_at)
         VALUES (?, ?, ?, 0, ?)
         ON CONFLICT (product_id, location) DO UPDATE SET on_hand = excluded.on_hand,
            updated_at = excluded.updated_at",
    )
    .bind(product_id)
    .bind(location)
    .bind(on_hand)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    if change != 0 || before.is_none() {
        sqlx::query(
            "INSERT INTO stock_movements (id, product_id, location, change, reason, reference, at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7().to_string())
        .bind(product_id)
        .bind(location)
        .bind(change)
        .bind(reason)
        .bind(reference)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    }
    Ok(change)
}

/// Finds a tier by name, creating it if needed.
pub(crate) async fn tier_id_for(conn: &mut SqliteConnection, name: &str) -> Result<String> {
    let name = name.trim();
    if let Some((id,)) = sqlx::query_as::<_, (String,)>("SELECT id FROM price_tiers WHERE name = ?")
        .bind(name)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?
    {
        return Ok(id);
    }
    let id = Uuid::now_v7().to_string();
    sqlx::query("INSERT INTO price_tiers (id, name, created_at) VALUES (?, ?, ?)")
        .bind(&id)
        .bind(name)
        .bind(now_ms())
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(id)
}

impl Db {
    // ---- price tiers ----

    pub async fn tiers(&self) -> Result<Vec<PriceTier>> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT id, name FROM price_tiers ORDER BY name COLLATE NOCASE")
                .fetch_all(self.pool())
                .await
                .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(id, name)| PriceTier { id, name })
            .collect())
    }

    /// Creates a tier, or renames one when `id` is set.
    pub async fn save_tier(&self, id: Option<&str>, name: &str) -> Result<PriceTier> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("enter a tier name".into()));
        }
        let dup = format!("there is already a tier called {name}");
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let id = match id.filter(|i| !i.is_empty()) {
            Some(id) => {
                let res = sqlx::query("UPDATE price_tiers SET name = ? WHERE id = ?")
                    .bind(name)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| unique_err(e, &dup))?;
                if res.rows_affected() == 0 {
                    return Err(Error::NotFound(format!("tier {id}")));
                }
                id.to_string()
            }
            None => {
                let id = Uuid::now_v7().to_string();
                sqlx::query("INSERT INTO price_tiers (id, name, created_at) VALUES (?, ?, ?)")
                    .bind(&id)
                    .bind(name)
                    .bind(now_ms())
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| unique_err(e, &dup))?;
                id
            }
        };
        insert_audit(
            &mut *tx,
            Actor::User,
            "tier.save",
            Some(&id),
            Some(serde_json::json!({ "name": name })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(PriceTier {
            id,
            name: name.to_string(),
        })
    }

    /// Deletes a tier and its rules. Its customers fall back to list prices.
    pub async fn delete_tier(&self, id: &str) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query("DELETE FROM price_tiers WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("tier {id}")));
        }
        insert_audit(&mut *tx, Actor::User, "tier.delete", Some(id), None).await?;
        tx.commit().await.map_err(db_err)
    }

    // ---- customers ----

    pub async fn customers(&self, search: Option<&str>, limit: u32) -> Result<Vec<CustomerRow>> {
        let mut b: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT ");
        b.push(CUSTOMER_COLS);
        b.push(
            " FROM customers c LEFT JOIN price_tiers t ON t.id = c.price_tier_id
              WHERE c.deleted_at IS NULL",
        );
        if let Some(s) = search.map(str::trim).filter(|s| !s.is_empty()) {
            let pat = like_pattern(s);
            b.push(" AND (");
            for (i, col) in [
                "c.name",
                "c.company",
                "c.email",
                "c.code",
                "c.domains",
                "c.phone",
            ]
            .iter()
            .enumerate()
            {
                if i > 0 {
                    b.push(" OR ");
                }
                b.push(*col)
                    .push(" LIKE ")
                    .push_bind(pat.clone())
                    .push(" ESCAPE '\\'");
            }
            b.push(")");
        }
        b.push(" ORDER BY COALESCE(NULLIF(c.company, ''), c.name) COLLATE NOCASE LIMIT ")
            .push_bind(limit.min(2000) as i64);
        let rows: Vec<CustomerDbRow> = b
            .build_query_as()
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?;
        Ok(rows.into_iter().map(CustomerDbRow::into_row).collect())
    }

    pub async fn customer(&self, id: &str) -> Result<CustomerRow> {
        let sql = format!(
            "SELECT {CUSTOMER_COLS} FROM customers c LEFT JOIN price_tiers t ON t.id = c.price_tier_id
             WHERE c.id = ? AND c.deleted_at IS NULL"
        );
        let row: Option<CustomerDbRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        row.map(CustomerDbRow::into_row)
            .ok_or_else(|| Error::NotFound(format!("customer {id}")))
    }

    /// Validates, saves and audits a customer. Returns it with its id.
    pub async fn save_customer(&self, c: &Customer) -> Result<Customer> {
        let mut c = c.normalized()?;
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        c.id = write_customer(&mut tx, &c, now_ms()).await?;
        insert_audit(
            &mut *tx,
            Actor::User,
            "customer.save",
            Some(&c.id),
            Some(serde_json::to_value(&c)?),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(c)
    }

    /// Hides a customer. The row stays, so old quotes keep their customer.
    pub async fn delete_customer(&self, id: &str) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE customers SET deleted_at = ?, code = NULL WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("customer {id}")));
        }
        sqlx::query("DELETE FROM customer_domains WHERE customer_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        insert_audit(&mut *tx, Actor::User, "customer.delete", Some(id), None).await?;
        tx.commit().await.map_err(db_err)
    }

    /// The customer a mail address belongs to: an exact email match first,
    /// then a match on the address's domain.
    pub async fn customer_for_address(&self, addr: &str) -> Result<Option<CustomerRow>> {
        let addr = addr.trim().to_lowercase();
        if addr.is_empty() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT {CUSTOMER_COLS} FROM customers c LEFT JOIN price_tiers t ON t.id = c.price_tier_id
             WHERE c.deleted_at IS NULL AND (
                c.email = ?1 OR c.id IN (SELECT customer_id FROM customer_domains WHERE domain = ?2))
             ORDER BY c.email = ?1 DESC, c.updated_at DESC LIMIT 1"
        );
        let row: Option<CustomerDbRow> = sqlx::query_as(&sql)
            .bind(&addr)
            .bind(domain_of(&addr).unwrap_or_default())
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        Ok(row.map(CustomerDbRow::into_row))
    }

    // ---- products ----

    pub async fn products(&self, q: &ProductQuery) -> Result<Vec<ProductRow>> {
        let mut b: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT * FROM (SELECT ");
        b.push(PRODUCT_COLS);
        b.push(" FROM products p WHERE p.deleted_at IS NULL");
        if !q.include_inactive {
            b.push(" AND p.active = 1");
        }
        if let Some(c) = q.category.as_deref().filter(|c| !c.is_empty()) {
            b.push(" AND p.category = ").push_bind(c.to_string());
        }
        if let Some(s) = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let pat = like_pattern(s);
            b.push(" AND (p.sku LIKE ")
                .push_bind(pat.clone())
                .push(" ESCAPE '\\' OR p.name LIKE ")
                .push_bind(pat.clone())
                .push(" ESCAPE '\\' OR p.category LIKE ")
                .push_bind(pat)
                .push(" ESCAPE '\\')");
        }
        b.push(")");
        if q.out_of_stock {
            b.push(" WHERE on_hand - reserved <= 0");
        }
        b.push(" ORDER BY sku COLLATE NOCASE LIMIT ")
            .push_bind(q.limit.min(5000) as i64)
            .push(" OFFSET ")
            .push_bind(q.offset as i64);
        let rows: Vec<ProductDbRow> = b
            .build_query_as()
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn product(&self, id: &str) -> Result<ProductRow> {
        let sql = format!(
            "SELECT {PRODUCT_COLS} FROM products p WHERE p.id = ? AND p.deleted_at IS NULL"
        );
        let row: Option<ProductDbRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        row.map(Into::into)
            .ok_or_else(|| Error::NotFound(format!("product {id}")))
    }

    pub async fn products_by_ids(&self, ids: &[String]) -> Result<Vec<ProductRow>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let mut b: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT ");
        b.push(PRODUCT_COLS);
        b.push(" FROM products p WHERE p.deleted_at IS NULL AND p.id IN (");
        let mut sep = b.separated(", ");
        for id in ids {
            sep.push_bind(id.clone());
        }
        b.push(")");
        let rows: Vec<ProductDbRow> = b
            .build_query_as()
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?;
        let mut out: Vec<ProductRow> = rows.into_iter().map(Into::into).collect();
        out.sort_by_key(|r| ids.iter().position(|i| *i == r.product.id));
        Ok(out)
    }

    /// Text of every active product, for meaning based search.
    pub async fn product_texts(&self) -> Result<Vec<(String, String)>> {
        let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
            "SELECT id, sku, name, description, category FROM products
             WHERE deleted_at IS NULL AND active = 1",
        )
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(id, sku, name, desc, cat)| (id, format!("{sku} {name} {desc} {cat}")))
            .collect())
    }

    /// Keyword search over products, best first. Returns ids.
    pub async fn search_products_fts(&self, text: &str, limit: u32) -> Result<Vec<String>> {
        let Some(q) = crate::fts_query(text) else {
            return Ok(vec![]);
        };
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT f.product_id FROM products_fts f JOIN products p ON p.id = f.product_id
             WHERE products_fts MATCH ? AND p.deleted_at IS NULL AND p.active = 1
             ORDER BY bm25(products_fts, 0.0, 4.0, 2.0, 1.0, 1.0) LIMIT ?",
        )
        .bind(q)
        .bind(limit as i64)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    pub async fn categories(&self) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT DISTINCT category FROM products
             WHERE deleted_at IS NULL AND category != '' ORDER BY category COLLATE NOCASE",
        )
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    pub async fn save_product(&self, p: &Product) -> Result<Product> {
        let mut p = p.normalized()?;
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        p.id = write_product(&mut tx, &p, now_ms()).await?;
        insert_audit(
            &mut *tx,
            Actor::User,
            "product.save",
            Some(&p.id),
            Some(serde_json::to_value(&p)?),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(p)
    }

    /// Hides a product. The row stays for old quotes and invoices.
    pub async fn delete_product(&self, id: &str) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query(
            "UPDATE products SET deleted_at = ?, active = 0 WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("product {id}")));
        }
        insert_audit(&mut *tx, Actor::User, "product.delete", Some(id), None).await?;
        tx.commit().await.map_err(db_err)
    }

    // ---- stock ----

    pub async fn stock_levels(&self, product_id: &str) -> Result<Vec<StockLevel>> {
        let rows: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT location, on_hand, reserved FROM stock_levels WHERE product_id = ?
             ORDER BY location COLLATE NOCASE",
        )
        .bind(product_id)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(location, on_hand, reserved)| StockLevel {
                location,
                on_hand,
                reserved,
            })
            .collect())
    }

    pub async fn stock_movements(
        &self,
        product_id: &str,
        limit: u32,
    ) -> Result<Vec<StockMovement>> {
        let rows: Vec<(String, String, i64, String, Option<String>, i64)> = sqlx::query_as(
            "SELECT id, location, change, reason, reference, at FROM stock_movements
             WHERE product_id = ? ORDER BY at DESC, id DESC LIMIT ?",
        )
        .bind(product_id)
        .bind(limit as i64)
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(
                |(id, location, change, reason, reference, at)| StockMovement {
                    id,
                    location,
                    change,
                    reason,
                    reference,
                    at,
                },
            )
            .collect())
    }

    /// Sets the counted stock at a location, as a person counted it.
    pub async fn set_stock(
        &self,
        product_id: &str,
        location: &str,
        on_hand: i64,
        note: Option<&str>,
    ) -> Result<i64> {
        let location = location.trim();
        if location.is_empty() {
            return Err(Error::Invalid("enter a location".into()));
        }
        self.product(product_id).await?;
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        let change = set_stock_in(
            &mut tx,
            product_id,
            location,
            on_hand,
            "adjust",
            note,
            now_ms(),
        )
        .await?;
        insert_audit(
            &mut *tx,
            Actor::User,
            "stock.set",
            Some(product_id),
            Some(serde_json::json!({ "location": location, "onHand": on_hand, "change": change })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(change)
    }

    // ---- price rules ----

    /// Rules that can apply to a product: its own, its category's, and
    /// those for every product. With no product, every rule.
    pub async fn price_rules(&self, product_id: Option<&str>) -> Result<Vec<PriceRule>> {
        let rows: Vec<RuleRow> = match product_id {
            Some(pid) => {
                let sql = format!(
                    "SELECT {RULE_COLS} FROM price_rules WHERE product_id = ?1
                        OR (product_id IS NULL AND (category IS NULL OR category = (
                            SELECT category FROM products WHERE id = ?1) COLLATE NOCASE))
                     ORDER BY product_id IS NULL, category IS NULL, tier_id, min_qty"
                );
                sqlx::query_as(&sql).bind(pid).fetch_all(self.pool()).await
            }
            None => {
                let sql = format!("SELECT {RULE_COLS} FROM price_rules ORDER BY created_at");
                sqlx::query_as(&sql).fetch_all(self.pool()).await
            }
        }
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn save_price_rule(&self, rule: &PriceRule) -> Result<PriceRule> {
        let mut r = rule.normalized()?;
        if let Some(pid) = &r.product_id {
            self.product(pid).await?;
        }
        let now = now_ms();
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        if r.id.is_empty() {
            r.id = Uuid::now_v7().to_string();
            sqlx::query(
                "INSERT INTO price_rules (id, tier_id, product_id, category, min_qty, unit_price_cents,
                    percent_off_bp, valid_from, valid_to, note, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&r.id)
            .bind(&r.tier_id)
            .bind(&r.product_id)
            .bind(&r.category)
            .bind(r.min_qty)
            .bind(r.unit_price_cents)
            .bind(r.percent_off_bp.map(|b| b as i64))
            .bind(r.valid_from)
            .bind(r.valid_to)
            .bind(&r.note)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        } else {
            let res = sqlx::query(
                "UPDATE price_rules SET tier_id = ?, product_id = ?, category = ?, min_qty = ?,
                    unit_price_cents = ?, percent_off_bp = ?, valid_from = ?, valid_to = ?, note = ?,
                    source = 'manual', updated_at = ?
                 WHERE id = ?",
            )
            .bind(&r.tier_id)
            .bind(&r.product_id)
            .bind(&r.category)
            .bind(r.min_qty)
            .bind(r.unit_price_cents)
            .bind(r.percent_off_bp.map(|b| b as i64))
            .bind(r.valid_from)
            .bind(r.valid_to)
            .bind(&r.note)
            .bind(now)
            .bind(&r.id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            if res.rows_affected() == 0 {
                return Err(Error::NotFound(format!("price rule {}", r.id)));
            }
        }
        insert_audit(
            &mut *tx,
            Actor::User,
            "price_rule.save",
            Some(&r.id),
            Some(serde_json::to_value(&r)?),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(r)
    }

    pub async fn delete_price_rule(&self, id: &str) -> Result<()> {
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        let res = sqlx::query("DELETE FROM price_rules WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Err(Error::NotFound(format!("price rule {id}")));
        }
        insert_audit(&mut *tx, Actor::User, "price_rule.delete", Some(id), None).await?;
        tx.commit().await.map_err(db_err)
    }

    /// The price of `qty` units of a product for a customer (or for anyone
    /// when `customer_id` is empty) at `at_ms`. Computed in Rust from the
    /// list price and rules. This is what quote drafting will call.
    pub async fn price(
        &self,
        product_id: &str,
        customer_id: Option<&str>,
        qty: i64,
        at_ms: i64,
    ) -> Result<PriceQuote> {
        let p = self.product(product_id).await?.product;
        let (tier_id, tier_name) = match customer_id.filter(|c| !c.is_empty()) {
            Some(cid) => {
                let c = self.customer(cid).await?;
                (c.customer.price_tier_id, c.tier_name)
            }
            None => (None, None),
        };
        let rules = self.price_rules(Some(product_id)).await?;
        price_for(
            &PricedProduct {
                id: &p.id,
                category: &p.category,
                list_price_cents: p.price_cents,
            },
            tier_id.as_deref(),
            tier_name.as_deref(),
            qty,
            at_ms,
            &rules,
        )
    }

    pub async fn business_counts(&self) -> Result<BusinessCounts> {
        let (customers, products, out_of_stock, rules): (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT
                (SELECT COUNT(*) FROM customers WHERE deleted_at IS NULL),
                (SELECT COUNT(*) FROM products WHERE deleted_at IS NULL AND active = 1),
                (SELECT COUNT(*) FROM products p WHERE p.deleted_at IS NULL AND p.active = 1
                    AND COALESCE((SELECT SUM(on_hand - reserved) FROM stock_levels s
                        WHERE s.product_id = p.id), 0) <= 0),
                (SELECT COUNT(*) FROM price_rules)",
        )
        .fetch_one(self.pool())
        .await
        .map_err(db_err)?;
        Ok(BusinessCounts {
            customers: customers as u32,
            products: products as u32,
            out_of_stock: out_of_stock as u32,
            price_rules: rules as u32,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn product(sku: &str, price: i64) -> Product {
        Product {
            sku: sku.into(),
            name: format!("Product {sku}"),
            price_cents: price,
            category: "Fasteners".into(),
            ..Product::empty()
        }
    }

    fn customer(company: &str, email: &str) -> Customer {
        Customer {
            company: company.into(),
            email: email.into(),
            ..Customer::empty()
        }
    }

    async fn audit_actions(db: &Db) -> Vec<String> {
        db.recent_audit(100)
            .await
            .unwrap()
            .into_iter()
            .map(|a| a.action)
            .collect()
    }

    #[tokio::test]
    async fn customers_save_search_match_and_delete() {
        let db = Db::open_in_memory().await.unwrap();
        let mut c = customer("Acme Pte Ltd", "Buyer@acme.sg");
        c.code = "C001".into();
        c.domains = vec!["acme.sg".into()];
        let saved = db.save_customer(&c).await.unwrap();
        assert_eq!(saved.email, "buyer@acme.sg");

        // Same code is a clear error.
        let mut other = customer("Other", "x@other.sg");
        other.code = "c001".into();
        assert!(matches!(
            db.save_customer(&other).await,
            Err(Error::Invalid(_))
        ));

        assert_eq!(db.customers(Some("acme"), 10).await.unwrap().len(), 1);
        assert_eq!(db.customers(Some("C00"), 10).await.unwrap().len(), 1);
        assert!(db.customers(Some("zzz"), 10).await.unwrap().is_empty());

        let by_email = db
            .customer_for_address("BUYER@acme.sg")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(by_email.customer.id, saved.id);
        let by_domain = db
            .customer_for_address("ops@acme.sg")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(by_domain.customer.id, saved.id);
        assert!(db
            .customer_for_address("a@else.sg")
            .await
            .unwrap()
            .is_none());

        let mut renamed = saved.clone();
        renamed.domains = vec![];
        db.save_customer(&renamed).await.unwrap();
        assert!(db
            .customer_for_address("ops@acme.sg")
            .await
            .unwrap()
            .is_none());

        db.delete_customer(&saved.id).await.unwrap();
        assert!(db.customers(None, 10).await.unwrap().is_empty());
        assert!(matches!(
            db.customer(&saved.id).await,
            Err(Error::NotFound(_))
        ));
        // The code is free again.
        db.save_customer(&other).await.unwrap();
        let actions = audit_actions(&db).await;
        assert!(actions.contains(&"customer.delete".to_string()));
        assert_eq!(actions.iter().filter(|a| *a == "customer.save").count(), 3);
    }

    #[tokio::test]
    async fn products_list_filter_and_soft_delete() {
        let db = Db::open_in_memory().await.unwrap();
        let a = db.save_product(&product("BLT-M8", 100)).await.unwrap();
        let mut b = product("NUT-M8", 20);
        b.category = "Nuts".into();
        let b = db.save_product(&b).await.unwrap();
        assert!(matches!(
            db.save_product(&product("blt-m8", 1)).await,
            Err(Error::Invalid(_))
        ));

        let q = ProductQuery {
            search: None,
            category: None,
            include_inactive: false,
            out_of_stock: false,
            limit: 50,
            offset: 0,
        };
        assert_eq!(db.products(&q).await.unwrap().len(), 2);
        let found = db
            .products(&ProductQuery {
                search: Some("nut".into()),
                ..q.clone()
            })
            .await
            .unwrap();
        assert_eq!(found[0].product.id, b.id);
        assert_eq!(db.categories().await.unwrap(), vec!["Fasteners", "Nuts"]);

        db.set_stock(&a.id, "Main", 10, Some("count"))
            .await
            .unwrap();
        let oos = db
            .products(&ProductQuery {
                out_of_stock: true,
                ..q.clone()
            })
            .await
            .unwrap();
        assert_eq!(oos.len(), 1);
        assert_eq!(oos[0].product.id, b.id);
        assert_eq!(db.product(&a.id).await.unwrap().available, 10);

        let ids = db.search_products_fts("m8 bolt", 10).await.unwrap();
        assert_eq!(ids.first(), Some(&a.id));
        assert_eq!(
            db.products_by_ids(&[b.id.clone(), a.id.clone()])
                .await
                .unwrap()[0]
                .product
                .id,
            b.id
        );

        db.delete_product(&a.id).await.unwrap();
        assert_eq!(db.products(&q).await.unwrap().len(), 1);
        assert!(db.search_products_fts("bolt", 10).await.unwrap().is_empty());
        // The SKU is free for a new product.
        db.save_product(&product("BLT-M8", 100)).await.unwrap();
        let counts = db.business_counts().await.unwrap();
        assert_eq!((counts.products, counts.out_of_stock), (2, 2));
    }

    #[tokio::test]
    async fn stock_changes_are_recorded() {
        let db = Db::open_in_memory().await.unwrap();
        let p = db.save_product(&product("A", 1)).await.unwrap();
        assert_eq!(db.set_stock(&p.id, "Main", 10, None).await.unwrap(), 10);
        assert_eq!(
            db.set_stock(&p.id, "Main", 7, Some("broken"))
                .await
                .unwrap(),
            -3
        );
        db.set_stock(&p.id, "Tuas", 5, None).await.unwrap();
        assert!(db.set_stock(&p.id, " ", 5, None).await.is_err());
        assert!(db.set_stock("nope", "Main", 5, None).await.is_err());
        let levels = db.stock_levels(&p.id).await.unwrap();
        assert_eq!(levels.len(), 2);
        assert_eq!(db.product(&p.id).await.unwrap().on_hand, 12);
        let moves = db.stock_movements(&p.id, 10).await.unwrap();
        assert_eq!(moves.len(), 3);
        assert_eq!(moves[1].change, -3);
        assert_eq!(moves[1].reference.as_deref(), Some("broken"));
        assert!(audit_actions(&db).await.contains(&"stock.set".to_string()));
    }

    #[tokio::test]
    async fn tiers_rules_and_prices() {
        let db = Db::open_in_memory().await.unwrap();
        let p = db.save_product(&product("BLT", 1000)).await.unwrap();
        let trade = db.save_tier(None, "Trade").await.unwrap();
        assert!(db.save_tier(None, "trade").await.is_err());
        let mut c = customer("Acme", "a@acme.sg");
        c.price_tier_id = Some(trade.id.clone());
        let c = db.save_customer(&c).await.unwrap();

        let rule = |tier: Option<&str>, min: i64, bp: u32| PriceRule {
            id: String::new(),
            tier_id: tier.map(str::to_string),
            product_id: None,
            category: Some("Fasteners".into()),
            min_qty: min,
            unit_price_cents: None,
            percent_off_bp: Some(bp),
            valid_from: None,
            valid_to: None,
            note: String::new(),
        };
        db.save_price_rule(&rule(None, 100, 500)).await.unwrap();
        let tr = db
            .save_price_rule(&rule(Some(&trade.id), 1, 1000))
            .await
            .unwrap();
        assert_eq!(db.price_rules(Some(&p.id)).await.unwrap().len(), 2);

        let anyone = db.price(&p.id, None, 10, now_ms()).await.unwrap();
        assert_eq!(anyone.unit_price_cents, 1000);
        let bulk = db.price(&p.id, None, 100, now_ms()).await.unwrap();
        assert_eq!(bulk.unit_price_cents, 950);
        let q = db.price(&p.id, Some(&c.id), 5, now_ms()).await.unwrap();
        assert_eq!(q.unit_price_cents, 900);
        assert_eq!(q.rule_id.as_deref(), Some(tr.id.as_str()));
        assert_eq!(q.explanation, "Trade tier, 10% off");

        let mut edited = tr.clone();
        edited.percent_off_bp = Some(2000);
        db.save_price_rule(&edited).await.unwrap();
        assert_eq!(
            db.price(&p.id, Some(&c.id), 5, now_ms())
                .await
                .unwrap()
                .unit_price_cents,
            800
        );

        db.delete_price_rule(&tr.id).await.unwrap();
        assert!(db.delete_price_rule(&tr.id).await.is_err());
        // Deleting a tier drops its rules and clears it from customers.
        db.save_price_rule(&rule(Some(&trade.id), 1, 1000))
            .await
            .unwrap();
        db.delete_tier(&trade.id).await.unwrap();
        assert_eq!(db.price_rules(None).await.unwrap().len(), 1);
        assert_eq!(
            db.customer(&c.id).await.unwrap().customer.price_tier_id,
            None
        );
        let actions = audit_actions(&db).await;
        for a in [
            "tier.save",
            "tier.delete",
            "price_rule.save",
            "price_rule.delete",
        ] {
            assert!(actions.contains(&a.to_string()), "{a} not audited");
        }
    }

    #[test]
    fn domains() {
        assert_eq!(domain_of("A <x@Acme.SG>").as_deref(), Some("acme.sg"));
        assert_eq!(domain_of("nope"), None);
    }
}
