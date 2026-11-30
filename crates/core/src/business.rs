//! Customers, products, stock and price rules. Money is in cents.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Customer {
    /// UUID v7. Empty when the UI creates a new customer.
    pub id: String,
    /// The company's own customer code, if it uses one. Unique.
    pub code: String,
    /// Contact person, or the company when there is no contact.
    pub name: String,
    pub company: String,
    pub email: String,
    pub phone: String,
    /// Mail from any address at these domains belongs to this customer.
    pub domains: Vec<String>,
    pub billing_address: String,
    pub tax_id: String,
    /// Days to pay, such as 30.
    pub payment_terms_days: u32,
    pub price_tier_id: Option<String>,
    pub notes: String,
}

impl Customer {
    pub fn empty() -> Self {
        Self {
            id: String::new(),
            code: String::new(),
            name: String::new(),
            company: String::new(),
            email: String::new(),
            phone: String::new(),
            domains: vec![],
            billing_address: String::new(),
            tax_id: String::new(),
            payment_terms_days: 30,
            price_tier_id: None,
            notes: String::new(),
        }
    }

    /// The name to show: the company if there is one, else the contact.
    pub fn display_name(&self) -> &str {
        if self.company.trim().is_empty() {
            &self.name
        } else {
            &self.company
        }
    }

    pub fn normalized(&self) -> Result<Self> {
        let mut c = self.clone();
        for f in [
            &mut c.code,
            &mut c.name,
            &mut c.company,
            &mut c.phone,
            &mut c.billing_address,
            &mut c.tax_id,
            &mut c.notes,
        ] {
            *f = f.trim().to_string();
        }
        c.email = c.email.trim().to_lowercase();
        let mut domains: Vec<String> = c
            .domains
            .iter()
            .map(|d| d.trim().trim_start_matches('@').to_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        domains.sort();
        domains.dedup();
        c.domains = domains;
        c.price_tier_id = c.price_tier_id.filter(|t| !t.trim().is_empty());
        if c.name.is_empty() && c.company.is_empty() {
            return Err(Error::Invalid("enter a name or a company".into()));
        }
        if c.name.is_empty() {
            c.name = c.company.clone();
        }
        if !c.email.is_empty() && !looks_like_email(&c.email) {
            return Err(Error::Invalid(format!(
                "{} is not an email address",
                c.email
            )));
        }
        if let Some(d) = c
            .domains
            .iter()
            .find(|d| !d.contains('.') || d.contains(' '))
        {
            return Err(Error::Invalid(format!("{d} is not a mail domain")));
        }
        if c.payment_terms_days > 365 {
            return Err(Error::Invalid(
                "payment terms cannot be over 365 days".into(),
            ));
        }
        Ok(c)
    }
}

pub fn looks_like_email(s: &str) -> bool {
    match s.split_once('@') {
        Some((user, domain)) => {
            !user.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !s.chars().any(|c| c.is_whitespace())
        }
        None => false,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub id: String,
    /// Stock keeping unit. Unique, compared without case.
    pub sku: String,
    pub name: String,
    pub description: String,
    /// Sales unit, such as `pc`, `box` or `m`.
    pub unit: String,
    /// List price before GST, in cents.
    #[specta(type = f64)]
    pub price_cents: i64,
    pub category: String,
    pub lead_time_days: u32,
    pub active: bool,
}

impl Product {
    pub fn empty() -> Self {
        Self {
            id: String::new(),
            sku: String::new(),
            name: String::new(),
            description: String::new(),
            unit: "pc".into(),
            price_cents: 0,
            category: String::new(),
            lead_time_days: 0,
            active: true,
        }
    }

    pub fn normalized(&self) -> Result<Self> {
        let mut p = self.clone();
        p.sku = p.sku.trim().to_string();
        p.name = p.name.trim().to_string();
        p.description = p.description.trim().to_string();
        p.unit = p.unit.trim().to_string();
        p.category = p.category.trim().to_string();
        if p.unit.is_empty() {
            p.unit = "pc".into();
        }
        if p.sku.is_empty() {
            return Err(Error::Invalid("enter a SKU".into()));
        }
        if p.sku.chars().any(char::is_control) {
            return Err(Error::Invalid(
                "the SKU has a hidden character in it".into(),
            ));
        }
        if p.name.is_empty() {
            return Err(Error::Invalid("enter a product name".into()));
        }
        if p.price_cents < 0 {
            return Err(Error::Invalid("a price cannot be negative".into()));
        }
        Ok(p)
    }
}

/// Stock at one location.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StockLevel {
    pub location: String,
    #[specta(type = f64)]
    pub on_hand: i64,
    /// Held for open orders. Phase 2 never changes it on its own.
    #[specta(type = f64)]
    pub reserved: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PriceTier {
    pub id: String,
    pub name: String,
}

/// One price rule. A rule either sets a unit price or takes a percentage
/// off the list price. Leave `tier_id` empty for every customer, and leave
/// both `product_id` and `category` empty for every product.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PriceRule {
    pub id: String,
    pub tier_id: Option<String>,
    pub product_id: Option<String>,
    pub category: Option<String>,
    /// The rule applies from this quantity up. 1 means always.
    #[specta(type = f64)]
    pub min_qty: i64,
    #[specta(type = Option<f64>)]
    pub unit_price_cents: Option<i64>,
    /// Basis points, so 10% off is 1000.
    pub percent_off_bp: Option<u32>,
    /// Unix milliseconds. Empty means no start or no end.
    #[specta(type = Option<f64>)]
    pub valid_from: Option<i64>,
    #[specta(type = Option<f64>)]
    pub valid_to: Option<i64>,
    pub note: String,
}

impl PriceRule {
    pub fn normalized(&self) -> Result<Self> {
        let mut r = self.clone();
        let clean = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        r.tier_id = clean(r.tier_id);
        r.product_id = clean(r.product_id);
        r.category = clean(r.category);
        r.note = r.note.trim().to_string();
        if r.product_id.is_some() {
            r.category = None;
        }
        if r.min_qty < 1 {
            r.min_qty = 1;
        }
        match (r.unit_price_cents, r.percent_off_bp) {
            (Some(_), Some(_)) | (None, None) => {
                return Err(Error::Invalid(
                    "a rule sets either a unit price or a percentage off, not both".into(),
                ))
            }
            (Some(p), None) if p < 0 => {
                return Err(Error::Invalid("a price cannot be negative".into()))
            }
            (None, Some(bp)) if bp == 0 || bp > 10_000 => {
                return Err(Error::Invalid(
                    "the percentage off must be above 0 and at most 100".into(),
                ))
            }
            _ => {}
        }
        if let (Some(a), Some(b)) = (r.valid_from, r.valid_to) {
            if b < a {
                return Err(Error::Invalid(
                    "the end date is before the start date".into(),
                ));
            }
        }
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn customer_needs_a_name_and_cleans_domains() {
        let mut c = Customer::empty();
        assert!(c.normalized().is_err());
        c.company = " Acme Pte Ltd ".into();
        c.email = " Buyer@Acme.SG ".into();
        c.domains = vec!["@Acme.sg".into(), "acme.sg".into(), " ".into()];
        let n = c.normalized().unwrap();
        assert_eq!(n.name, "Acme Pte Ltd");
        assert_eq!(n.email, "buyer@acme.sg");
        assert_eq!(n.domains, vec!["acme.sg"]);
        c.email = "not an email".into();
        assert!(c.normalized().is_err());
    }

    #[test]
    fn product_needs_sku_and_name() {
        let mut p = Product::empty();
        p.sku = "BLT-M8".into();
        assert!(p.normalized().is_err());
        p.name = "M8 bolt".into();
        p.unit = " ".into();
        assert_eq!(p.normalized().unwrap().unit, "pc");
        p.price_cents = -1;
        assert!(p.normalized().is_err());
    }

    #[test]
    fn rule_sets_price_or_percent() {
        let mut r = PriceRule {
            id: String::new(),
            tier_id: Some(" ".into()),
            product_id: Some("p".into()),
            category: Some("Bolts".into()),
            min_qty: 0,
            unit_price_cents: Some(100),
            percent_off_bp: Some(500),
            valid_from: None,
            valid_to: None,
            note: String::new(),
        };
        assert!(r.normalized().is_err());
        r.percent_off_bp = None;
        let n = r.normalized().unwrap();
        assert_eq!(n.tier_id, None);
        assert_eq!(n.category, None, "a product rule drops the category");
        assert_eq!(n.min_qty, 1);
        r.unit_price_cents = None;
        r.percent_off_bp = Some(20_000);
        assert!(r.normalized().is_err());
    }
}
