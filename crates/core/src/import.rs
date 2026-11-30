//! Spreadsheet import: what a sheet holds, which column feeds which field,
//! and turning rows into typed records.
//!
//! The AI only suggests a [`SheetMapping`]. The user confirms it, then the
//! code here parses every cell. The model never retypes a value, so prices
//! and quantities come straight from the sheet.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::money::{parse_cents, parse_qty, remove_gst};
use crate::{Error, Result};

/// What one sheet holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SheetKind {
    Products,
    Customers,
    /// Stock counts by SKU, optionally per location.
    Stock,
    /// Price lists: a price per SKU, optionally per tier and minimum quantity.
    Prices,
    /// Leave this sheet out.
    Skip,
}

impl SheetKind {
    pub const ALL: [SheetKind; 5] = [
        SheetKind::Products,
        SheetKind::Customers,
        SheetKind::Stock,
        SheetKind::Prices,
        SheetKind::Skip,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SheetKind::Products => "products",
            SheetKind::Customers => "customers",
            SheetKind::Stock => "stock",
            SheetKind::Prices => "prices",
            SheetKind::Skip => "skip",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str() == s.trim().to_lowercase())
    }

    /// Fields a sheet of this kind can fill.
    pub fn fields(self) -> &'static [Field] {
        use Field::*;
        match self {
            SheetKind::Products => &[
                Sku,
                Name,
                Description,
                Unit,
                Price,
                Category,
                LeadTimeDays,
                StockQty,
                Location,
            ],
            SheetKind::Customers => &[
                CustomerCode,
                Name,
                Company,
                Email,
                Phone,
                Address,
                TaxId,
                PaymentTerms,
                Tier,
            ],
            SheetKind::Stock => &[Sku, StockQty, Location],
            SheetKind::Prices => &[Sku, Price, Tier, MinQty],
            SheetKind::Skip => &[],
        }
    }

    /// Fields a row must have.
    pub fn required(self) -> &'static [Field] {
        use Field::*;
        match self {
            SheetKind::Products => &[Sku, Name],
            // Or a company, checked in `validated`.
            SheetKind::Customers => &[Name],
            SheetKind::Stock => &[Sku, StockQty],
            SheetKind::Prices => &[Sku, Price],
            SheetKind::Skip => &[],
        }
    }
}

/// A field a column can map to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Field {
    Sku,
    Name,
    Description,
    Unit,
    Price,
    Category,
    LeadTimeDays,
    StockQty,
    Location,
    CustomerCode,
    Company,
    Email,
    Phone,
    Address,
    TaxId,
    PaymentTerms,
    Tier,
    MinQty,
}

impl Field {
    pub const ALL: [Field; 18] = [
        Field::Sku,
        Field::Name,
        Field::Description,
        Field::Unit,
        Field::Price,
        Field::Category,
        Field::LeadTimeDays,
        Field::StockQty,
        Field::Location,
        Field::CustomerCode,
        Field::Company,
        Field::Email,
        Field::Phone,
        Field::Address,
        Field::TaxId,
        Field::PaymentTerms,
        Field::Tier,
        Field::MinQty,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Field::Sku => "sku",
            Field::Name => "name",
            Field::Description => "description",
            Field::Unit => "unit",
            Field::Price => "price",
            Field::Category => "category",
            Field::LeadTimeDays => "lead_time_days",
            Field::StockQty => "stock_qty",
            Field::Location => "location",
            Field::CustomerCode => "customer_code",
            Field::Company => "company",
            Field::Email => "email",
            Field::Phone => "phone",
            Field::Address => "address",
            Field::TaxId => "tax_id",
            Field::PaymentTerms => "payment_terms",
            Field::Tier => "tier",
            Field::MinQty => "min_qty",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_lowercase();
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }

    /// Header words that usually mean this field. Used when no AI is set up.
    fn synonyms(self) -> &'static [&'static str] {
        match self {
            Field::Sku => &[
                "sku",
                "item code",
                "item no",
                "part no",
                "part number",
                "product code",
                "code",
                "item #",
                "part #",
                "model",
            ],
            Field::Name => &[
                "name",
                "product",
                "product name",
                "item",
                "item name",
                "contact",
                "contact name",
                "customer name",
                "customer",
            ],
            Field::Description => &["description", "desc", "details", "specification", "spec"],
            Field::Unit => &["unit", "uom", "units", "unit of measure"],
            Field::Price => &[
                "price",
                "unit price",
                "list price",
                "selling price",
                "price (sgd)",
                "sgd",
                "rate",
                "cost",
                "amount",
            ],
            Field::Category => &["category", "type", "group", "product type", "class"],
            Field::LeadTimeDays => &[
                "lead time",
                "lead time days",
                "lead days",
                "lead time (days)",
            ],
            Field::StockQty => &[
                "stock",
                "qty",
                "quantity",
                "on hand",
                "in stock",
                "qty on hand",
                "balance",
                "stock qty",
            ],
            Field::Location => &["location", "warehouse", "store", "bin"],
            Field::CustomerCode => &[
                "customer code",
                "cust code",
                "account",
                "account no",
                "customer id",
                "cust id",
                "client code",
            ],
            Field::Company => &[
                "company",
                "company name",
                "organisation",
                "organization",
                "business",
            ],
            Field::Email => &["email", "e-mail", "email address", "mail"],
            Field::Phone => &["phone", "tel", "telephone", "mobile", "contact no", "hp"],
            Field::Address => &["address", "billing address", "addr"],
            Field::TaxId => &["uen", "gst no", "gst reg no", "tax id", "registration no"],
            Field::PaymentTerms => &["terms", "payment terms", "credit terms"],
            Field::Tier => &[
                "tier",
                "price tier",
                "price level",
                "price list",
                "customer type",
                "level",
            ],
            Field::MinQty => &[
                "min qty",
                "minimum qty",
                "moq",
                "min order",
                "from qty",
                "break",
            ],
        }
    }
}

/// The confirmed (or suggested) mapping for one sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SheetMapping {
    pub sheet: String,
    pub kind: SheetKind,
    /// One entry per column, in order. `None` ignores that column.
    pub columns: Vec<Option<Field>>,
    /// Prices in this sheet already include GST, so they are converted to
    /// the price before GST on import.
    pub prices_include_gst: bool,
}

impl SheetMapping {
    /// Drops fields the kind does not use and repeated fields, and checks
    /// the required fields are present.
    pub fn validated(&self) -> Result<Self> {
        let mut m = self.clone();
        let allowed = m.kind.fields();
        let mut seen = HashSet::new();
        for c in m.columns.iter_mut() {
            if let Some(f) = c {
                if !allowed.contains(f) || !seen.insert(*f) {
                    *c = None;
                }
            }
        }
        let has_name = seen.contains(&Field::Name) || seen.contains(&Field::Company);
        if let Some(f) = m
            .kind
            .required()
            .iter()
            .find(|f| !(seen.contains(f) || **f == Field::Name && has_name))
        {
            return Err(Error::Invalid(format!(
                "sheet \"{}\" needs a column for {}",
                m.sheet,
                label(*f)
            )));
        }
        Ok(m)
    }

    fn col(&self, f: Field) -> Option<usize> {
        self.columns.iter().position(|c| *c == Some(f))
    }
}

/// Plain name of a field, for messages.
pub fn label(f: Field) -> &'static str {
    match f {
        Field::Sku => "SKU",
        Field::Name => "name",
        Field::Description => "description",
        Field::Unit => "unit",
        Field::Price => "price",
        Field::Category => "category",
        Field::LeadTimeDays => "lead time",
        Field::StockQty => "stock quantity",
        Field::Location => "location",
        Field::CustomerCode => "customer code",
        Field::Company => "company",
        Field::Email => "email",
        Field::Phone => "phone",
        Field::Address => "address",
        Field::TaxId => "tax id",
        Field::PaymentTerms => "payment terms",
        Field::Tier => "price tier",
        Field::MinQty => "minimum quantity",
    }
}

/// Lower case, no punctuation, no "(SGD)" style notes.
fn norm_header(h: &str) -> String {
    let mut s = String::new();
    let mut depth = 0;
    for c in h.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if depth <= 0 => s.push(c),
            _ => {}
        }
    }
    s.trim()
        .to_lowercase()
        .replace(['_', '.', ':'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Guesses a mapping from header names alone. Used when AI is off, and as
/// a starting point the user can fix.
pub fn guess_mapping(sheet: &str, headers: &[String]) -> SheetMapping {
    let norm: Vec<String> = headers.iter().map(|h| norm_header(h)).collect();
    let has = |f: Field| norm.iter().any(|h| f.synonyms().contains(&h.as_str()));
    let customerish = norm
        .iter()
        .any(|h| h.contains("customer") || h.contains("client"));
    let kind = if has(Field::Email) || has(Field::Company) || customerish && !has(Field::Sku) {
        SheetKind::Customers
    } else if has(Field::Sku) && has(Field::Name) {
        SheetKind::Products
    } else if has(Field::Sku) && has(Field::Price) {
        SheetKind::Prices
    } else if has(Field::Sku) && has(Field::StockQty) {
        SheetKind::Stock
    } else {
        SheetKind::Skip
    };
    let allowed = kind.fields();
    let mut used = HashSet::new();
    let columns = norm
        .iter()
        .map(|h| {
            let f = allowed
                .iter()
                .copied()
                .find(|f| !used.contains(f) && f.synonyms().contains(&h.as_str()))?;
            used.insert(f);
            Some(f)
        })
        .collect();
    SheetMapping {
        sheet: sheet.to_string(),
        kind,
        columns,
        prices_include_gst: headers.iter().any(|h| {
            let h = h.to_lowercase();
            h.contains("incl") && h.contains("gst")
        }),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProductRecord {
    pub sku: String,
    pub name: String,
    pub description: Option<String>,
    pub unit: Option<String>,
    pub price_cents: Option<i64>,
    pub category: Option<String>,
    pub lead_time_days: Option<u32>,
    pub stock: Option<(String, i64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CustomerRecord {
    pub code: Option<String>,
    pub name: String,
    pub company: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub address: Option<String>,
    pub tax_id: Option<String>,
    pub payment_terms_days: Option<u32>,
    pub tier: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StockRecord {
    pub sku: String,
    pub location: String,
    pub on_hand: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PriceRecord {
    pub sku: String,
    pub tier: Option<String>,
    pub min_qty: i64,
    pub price_cents: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Product(ProductRecord),
    Customer(CustomerRecord),
    Stock(StockRecord),
    Price(PriceRecord),
}

/// A row that could not be imported, with its spreadsheet row number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RowProblem {
    pub sheet: String,
    /// 1 based, as Excel shows it.
    pub row: u32,
    pub message: String,
}

/// Rows parsed from one sheet.
#[derive(Debug, Clone, Default)]
pub struct Parsed {
    /// Each record with its spreadsheet row number.
    pub records: Vec<(u32, Record)>,
    pub problems: Vec<RowProblem>,
}

/// Default stock location when a sheet does not name one.
pub const MAIN_LOCATION: &str = "Main";

fn parse_days(s: &str) -> Option<u32> {
    // "30", "30 days", "Net 30", "C.O.D." (0).
    let lower = s.trim().to_lowercase();
    if lower.starts_with("cod") || lower.starts_with("c.o.d") || lower == "cash" {
        return Some(0);
    }
    let digits: String = lower
        .split(|c: char| !c.is_ascii_digit())
        .find(|p| !p.is_empty())?
        .to_string();
    digits.parse().ok()
}

/// Parses rows. `rows` are the data rows under the header, `first_row` is
/// the spreadsheet row number of the first one. `gst_rate_bp` is used when
/// prices include GST.
pub fn parse_rows(
    mapping: &SheetMapping,
    rows: &[Vec<String>],
    first_row: u32,
    gst_rate_bp: u32,
) -> Result<Parsed> {
    let m = mapping.validated()?;
    let mut out = Parsed::default();
    if m.kind == SheetKind::Skip {
        return Ok(out);
    }
    let mut seen_keys = HashSet::new();
    for (i, row) in rows.iter().enumerate() {
        let row_no = first_row + i as u32;
        let get = |f: Field| -> Option<String> {
            let v = row.get(m.col(f)?)?.trim();
            (!v.is_empty()).then(|| v.to_string())
        };
        if row.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let mut problem = |msg: String| {
            out.problems.push(RowProblem {
                sheet: m.sheet.clone(),
                row: row_no,
                message: msg,
            })
        };
        let price = |s: Option<String>| -> std::result::Result<Option<i64>, String> {
            match s {
                None => Ok(None),
                Some(s) => match parse_cents(&s) {
                    Some(c) if m.prices_include_gst => Ok(Some(remove_gst(c, gst_rate_bp))),
                    Some(c) => Ok(Some(c)),
                    None => Err(format!("price \"{s}\" is not a plain amount")),
                },
            }
        };
        let qty = |f: Field, s: Option<String>| -> std::result::Result<Option<i64>, String> {
            match s {
                None => Ok(None),
                Some(s) => parse_qty(&s)
                    .map(Some)
                    .ok_or_else(|| format!("{} \"{s}\" is not a whole number", label(f))),
            }
        };

        let record = match m.kind {
            SheetKind::Products => {
                let (Some(sku), Some(name)) = (get(Field::Sku), get(Field::Name)) else {
                    problem("missing SKU or name".into());
                    continue;
                };
                let price_cents = match price(get(Field::Price)) {
                    Ok(p) => p,
                    Err(e) => {
                        problem(e);
                        continue;
                    }
                };
                let stock = match qty(Field::StockQty, get(Field::StockQty)) {
                    Ok(q) => q.map(|q| {
                        (
                            get(Field::Location).unwrap_or_else(|| MAIN_LOCATION.into()),
                            q,
                        )
                    }),
                    Err(e) => {
                        problem(e);
                        continue;
                    }
                };
                if !seen_keys.insert(sku.to_lowercase()) {
                    problem(format!("SKU {sku} appears more than once in this sheet"));
                    continue;
                }
                Record::Product(ProductRecord {
                    sku,
                    name,
                    description: get(Field::Description),
                    unit: get(Field::Unit),
                    price_cents,
                    category: get(Field::Category),
                    lead_time_days: get(Field::LeadTimeDays).and_then(|s| parse_days(&s)),
                    stock,
                })
            }
            SheetKind::Customers => {
                let company = get(Field::Company);
                let Some(name) = get(Field::Name).or_else(|| company.clone()) else {
                    problem("missing a name".into());
                    continue;
                };
                let email = get(Field::Email).map(|e| e.to_lowercase());
                if let Some(e) = &email {
                    if !crate::business::looks_like_email(e) {
                        problem(format!("{e} is not an email address"));
                        continue;
                    }
                }
                let code = get(Field::CustomerCode);
                let key = code
                    .clone()
                    .or_else(|| email.clone())
                    .unwrap_or_else(|| name.clone())
                    .to_lowercase();
                if !seen_keys.insert(key) {
                    problem(format!(
                        "customer {name} appears more than once in this sheet"
                    ));
                    continue;
                }
                Record::Customer(CustomerRecord {
                    code,
                    name,
                    company,
                    email,
                    phone: get(Field::Phone),
                    address: get(Field::Address),
                    tax_id: get(Field::TaxId),
                    payment_terms_days: get(Field::PaymentTerms).and_then(|s| parse_days(&s)),
                    tier: get(Field::Tier),
                })
            }
            SheetKind::Stock => {
                let Some(sku) = get(Field::Sku) else {
                    problem("missing SKU".into());
                    continue;
                };
                let on_hand = match qty(Field::StockQty, get(Field::StockQty)) {
                    Ok(Some(q)) => q,
                    Ok(None) => {
                        problem("missing stock quantity".into());
                        continue;
                    }
                    Err(e) => {
                        problem(e);
                        continue;
                    }
                };
                let location = get(Field::Location).unwrap_or_else(|| MAIN_LOCATION.into());
                if !seen_keys.insert(format!(
                    "{}\u{0}{}",
                    sku.to_lowercase(),
                    location.to_lowercase()
                )) {
                    problem(format!("SKU {sku} at {location} appears more than once"));
                    continue;
                }
                Record::Stock(StockRecord {
                    sku,
                    location,
                    on_hand,
                })
            }
            SheetKind::Prices => {
                let Some(sku) = get(Field::Sku) else {
                    problem("missing SKU".into());
                    continue;
                };
                let price_cents = match price(get(Field::Price)) {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        problem("missing price".into());
                        continue;
                    }
                    Err(e) => {
                        problem(e);
                        continue;
                    }
                };
                let min_qty = match qty(Field::MinQty, get(Field::MinQty)) {
                    Ok(q) => q.unwrap_or(1).max(1),
                    Err(e) => {
                        problem(e);
                        continue;
                    }
                };
                let tier = get(Field::Tier);
                let key = format!(
                    "{}\u{0}{}\u{0}{min_qty}",
                    sku.to_lowercase(),
                    tier.as_deref().unwrap_or("").to_lowercase()
                );
                if !seen_keys.insert(key) {
                    problem(format!("price for {sku} appears more than once"));
                    continue;
                }
                Record::Price(PriceRecord {
                    sku,
                    tier,
                    min_qty,
                    price_cents,
                })
            }
            SheetKind::Skip => unreachable!(),
        };
        out.records.push((row_no, record));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn guesses_common_layouts() {
        let m = guess_mapping(
            "Items",
            &s(&[
                "Item Code",
                "Description",
                "Unit Price (SGD)",
                "UOM",
                "Qty on hand",
            ]),
        );
        assert_eq!(m.kind, SheetKind::Prices);
        // Without a name column a SKU and price sheet is a price list.
        assert_eq!(m.columns[0], Some(Field::Sku));

        let m = guess_mapping(
            "Products",
            &s(&["SKU", "Product Name", "Price", "Stock", "Notes"]),
        );
        assert_eq!(m.kind, SheetKind::Products);
        assert_eq!(
            m.columns,
            vec![
                Some(Field::Sku),
                Some(Field::Name),
                Some(Field::Price),
                Some(Field::StockQty),
                None
            ]
        );

        let m = guess_mapping(
            "Clients",
            &s(&["Company", "Contact", "Email", "Terms", "Price level"]),
        );
        assert_eq!(m.kind, SheetKind::Customers);
        assert_eq!(m.columns[4], Some(Field::Tier));

        let m = guess_mapping("Notes", &s(&["Remarks"]));
        assert_eq!(m.kind, SheetKind::Skip);

        let m = guess_mapping("P", &s(&["SKU", "Name", "Price incl GST"]));
        assert!(m.prices_include_gst);
    }

    #[test]
    fn validation_drops_bad_columns_and_needs_required() {
        let m = SheetMapping {
            sheet: "S".into(),
            kind: SheetKind::Stock,
            columns: vec![
                Some(Field::Sku),
                Some(Field::Email),
                Some(Field::Sku),
                Some(Field::StockQty),
            ],
            prices_include_gst: false,
        };
        let v = m.validated().unwrap();
        assert_eq!(
            v.columns,
            vec![Some(Field::Sku), None, None, Some(Field::StockQty)]
        );
        let m = SheetMapping {
            columns: vec![Some(Field::Sku)],
            ..m
        };
        assert!(m.validated().is_err());
    }

    #[test]
    fn parses_product_rows_and_reports_problems() {
        let m = SheetMapping {
            sheet: "Products".into(),
            kind: SheetKind::Products,
            columns: vec![
                Some(Field::Sku),
                Some(Field::Name),
                Some(Field::Price),
                Some(Field::StockQty),
                Some(Field::LeadTimeDays),
            ],
            prices_include_gst: true,
        };
        let rows = vec![
            s(&["BLT-M8", "M8 bolt", "S$1.09", "1,200", "7 days"]),
            s(&["", "", "", "", ""]),
            s(&["NUT-M8", "M8 nut", "$12.50 / box", "5", ""]),
            s(&["blt-m8", "Again", "1", "", ""]),
            s(&["WSH", "", "1", "", ""]),
            s(&["WSH-8", "Washer", "", "2.5", ""]),
            s(&["WSH-9", "Washer 9", "", "", ""]),
        ];
        let p = parse_rows(&m, &rows, 2, 900).unwrap();
        assert_eq!(p.records.len(), 2);
        let (row, Record::Product(first)) = &p.records[0] else {
            panic!()
        };
        assert_eq!(*row, 2);
        assert_eq!(first.price_cents, Some(100), "1.09 incl 9% GST is 1.00");
        assert_eq!(first.stock, Some((MAIN_LOCATION.to_string(), 1200)));
        assert_eq!(first.lead_time_days, Some(7));
        let rows_with_problems: Vec<u32> = p.problems.iter().map(|p| p.row).collect();
        assert_eq!(rows_with_problems, vec![4, 5, 6, 7]);
        assert!(p.problems[1].message.contains("more than once"));
    }

    #[test]
    fn parses_customers_prices_and_stock() {
        let m = SheetMapping {
            sheet: "C".into(),
            kind: SheetKind::Customers,
            columns: vec![
                Some(Field::Company),
                Some(Field::Email),
                Some(Field::PaymentTerms),
            ],
            prices_include_gst: false,
        };
        let p = parse_rows(
            &m,
            &[
                s(&["Acme", "Buy@Acme.sg", "Net 60"]),
                s(&["Bad", "nope", ""]),
            ],
            2,
            900,
        )
        .unwrap();
        let Record::Customer(c) = &p.records[0].1 else {
            panic!()
        };
        assert_eq!(c.name, "Acme");
        assert_eq!(c.email.as_deref(), Some("buy@acme.sg"));
        assert_eq!(c.payment_terms_days, Some(60));
        assert_eq!(p.problems.len(), 1);

        let m = SheetMapping {
            sheet: "P".into(),
            kind: SheetKind::Prices,
            columns: vec![
                Some(Field::Sku),
                Some(Field::Tier),
                Some(Field::MinQty),
                Some(Field::Price),
            ],
            prices_include_gst: false,
        };
        let p = parse_rows(
            &m,
            &[s(&["A", "Trade", "100", "0.80"]), s(&["A", "", "", "1"])],
            2,
            900,
        )
        .unwrap();
        assert_eq!(
            p.records[0].1,
            Record::Price(PriceRecord {
                sku: "A".into(),
                tier: Some("Trade".into()),
                min_qty: 100,
                price_cents: 80
            })
        );
        let Record::Price(r) = &p.records[1].1 else {
            panic!()
        };
        assert_eq!((r.min_qty, r.tier.clone()), (1, None));

        let m = SheetMapping {
            sheet: "S".into(),
            kind: SheetKind::Stock,
            columns: vec![
                Some(Field::Sku),
                Some(Field::Location),
                Some(Field::StockQty),
            ],
            prices_include_gst: false,
        };
        let p = parse_rows(
            &m,
            &[
                s(&["A", "Tuas", "10"]),
                s(&["A", "", "4"]),
                s(&["A", "tuas", "1"]),
            ],
            2,
            900,
        )
        .unwrap();
        assert_eq!(p.records.len(), 2);
        assert_eq!(p.problems.len(), 1);
    }

    #[test]
    fn payment_terms_words() {
        assert_eq!(parse_days("COD"), Some(0));
        assert_eq!(parse_days("30 days"), Some(30));
        assert_eq!(parse_days("Net 45"), Some(45));
        assert_eq!(parse_days("on account"), None);
    }
}
