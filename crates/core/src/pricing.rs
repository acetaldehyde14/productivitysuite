//! Works out a unit price from the list price and the price rules.
//!
//! This is plain Rust over integers. AI never sets a price: later phases
//! call this with ids and quantities and quote back what it returns.
//!
//! How a rule is picked, when several apply:
//! 1. A rule for this product beats a rule for its category, which beats
//!    a rule for every product.
//! 2. Then a rule for the customer's tier beats a rule for every customer.
//! 3. Then the rule with the highest minimum quantity wins (volume breaks).
//! 4. If rules still tie, the lowest price wins.
//!
//! When no rule applies, the list price is used.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::money::percent_off;
use crate::{Error, PriceRule, Result};

/// What the pricing needs to know about one product.
#[derive(Debug, Clone)]
pub struct PricedProduct<'a> {
    pub id: &'a str,
    pub category: &'a str,
    pub list_price_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PriceQuote {
    #[specta(type = f64)]
    pub qty: i64,
    #[specta(type = f64)]
    pub list_price_cents: i64,
    #[specta(type = f64)]
    pub unit_price_cents: i64,
    /// `unit_price_cents * qty`, before GST.
    #[specta(type = f64)]
    pub line_total_cents: i64,
    /// The rule used, or none for the list price.
    pub rule_id: Option<String>,
    /// Plain words for the user, such as "Trade tier, 100+ units, 10% off".
    pub explanation: String,
}

fn applies(r: &PriceRule, p: &PricedProduct, tier: Option<&str>, qty: i64, at_ms: i64) -> bool {
    let product_ok = match (&r.product_id, &r.category) {
        (Some(id), _) => id == p.id,
        (None, Some(cat)) => cat.eq_ignore_ascii_case(p.category.trim()),
        (None, None) => true,
    };
    let tier_ok = match &r.tier_id {
        Some(t) => Some(t.as_str()) == tier,
        None => true,
    };
    product_ok
        && tier_ok
        && qty >= r.min_qty
        && r.valid_from.is_none_or(|f| at_ms >= f)
        && r.valid_to.is_none_or(|t| at_ms <= t)
}

fn unit_price(r: &PriceRule, list: i64) -> i64 {
    match (r.unit_price_cents, r.percent_off_bp) {
        (Some(p), _) => p,
        (None, Some(bp)) => percent_off(list, bp),
        (None, None) => list,
    }
}

fn rank(r: &PriceRule) -> (u8, u8, i64) {
    let scope = if r.product_id.is_some() {
        2
    } else if r.category.is_some() {
        1
    } else {
        0
    };
    (scope, r.tier_id.is_some() as u8, r.min_qty)
}

/// Prices `qty` units of a product for a customer in `tier` at `at_ms`.
/// `tier_name` only feeds the explanation.
pub fn price_for(
    product: &PricedProduct,
    tier: Option<&str>,
    tier_name: Option<&str>,
    qty: i64,
    at_ms: i64,
    rules: &[PriceRule],
) -> Result<PriceQuote> {
    if qty < 1 {
        return Err(Error::Invalid("the quantity must be at least 1".into()));
    }
    let list = product.list_price_cents;
    let best = rules
        .iter()
        .filter(|r| applies(r, product, tier, qty, at_ms))
        .max_by(|a, b| {
            rank(a)
                .cmp(&rank(b))
                // Lower price is better, so compare b to a.
                .then_with(|| unit_price(b, list).cmp(&unit_price(a, list)))
        });
    let unit = best.map(|r| unit_price(r, list)).unwrap_or(list);
    let line = unit
        .checked_mul(qty)
        .ok_or_else(|| Error::Invalid("that quantity is too large to price".into()))?;
    let explanation = match best {
        None => "List price".to_string(),
        Some(r) => {
            let mut parts = vec![];
            match (&r.tier_id, tier_name) {
                (Some(_), Some(n)) => parts.push(format!("{n} tier")),
                (Some(_), None) => parts.push("Tier price".to_string()),
                (None, _) => {}
            }
            if r.min_qty > 1 {
                parts.push(format!("{}+ units", r.min_qty));
            }
            match (r.unit_price_cents, r.percent_off_bp) {
                (Some(_), _) => parts.push("fixed price".into()),
                (None, Some(bp)) => parts.push(format!("{} off", percent_label(bp))),
                _ => {}
            }
            if !r.note.is_empty() {
                parts.push(r.note.clone());
            }
            let mut s = parts.join(", ");
            if let Some(first) = s.get(0..1) {
                s = first.to_uppercase() + &s[1..];
            }
            s
        }
    };
    Ok(PriceQuote {
        qty,
        list_price_cents: list,
        unit_price_cents: unit,
        line_total_cents: line,
        rule_id: best.map(|r| r.id.clone()),
        explanation,
    })
}

/// `1250` becomes `12.5%`.
pub fn percent_label(bp: u32) -> String {
    if bp.is_multiple_of(100) {
        format!("{}%", bp / 100)
    } else {
        let s = format!("{}.{:02}", bp / 100, bp % 100);
        format!("{}%", s.trim_end_matches('0'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str) -> PriceRule {
        PriceRule {
            id: id.into(),
            tier_id: None,
            product_id: None,
            category: None,
            min_qty: 1,
            unit_price_cents: None,
            percent_off_bp: None,
            valid_from: None,
            valid_to: None,
            note: String::new(),
        }
    }

    const P: PricedProduct = PricedProduct {
        id: "bolt",
        category: "Fasteners",
        list_price_cents: 1000,
    };

    #[test]
    fn list_price_when_no_rule_applies() {
        let q = price_for(&P, None, None, 3, 0, &[]).unwrap();
        assert_eq!(q.unit_price_cents, 1000);
        assert_eq!(q.line_total_cents, 3000);
        assert_eq!(q.rule_id, None);
        assert_eq!(q.explanation, "List price");
        assert!(price_for(&P, None, None, 0, 0, &[]).is_err());
    }

    #[test]
    fn volume_breaks_pick_the_highest_reached() {
        let mut r10 = rule("10");
        r10.product_id = Some("bolt".into());
        r10.min_qty = 10;
        r10.unit_price_cents = Some(900);
        let mut r100 = r10.clone();
        r100.id = "100".into();
        r100.min_qty = 100;
        r100.unit_price_cents = Some(800);
        let rules = [r10, r100];
        assert_eq!(
            price_for(&P, None, None, 9, 0, &rules)
                .unwrap()
                .unit_price_cents,
            1000
        );
        assert_eq!(
            price_for(&P, None, None, 10, 0, &rules)
                .unwrap()
                .unit_price_cents,
            900
        );
        let q = price_for(&P, None, None, 250, 0, &rules).unwrap();
        assert_eq!(q.unit_price_cents, 800);
        assert_eq!(q.line_total_cents, 200_000);
        assert_eq!(q.explanation, "100+ units, fixed price");
    }

    #[test]
    fn product_beats_category_beats_all_and_tier_beats_general() {
        let mut all = rule("all");
        all.percent_off_bp = Some(5000);
        let mut cat = rule("cat");
        cat.category = Some("fasteners".into());
        cat.percent_off_bp = Some(1000);
        let mut cat_tier = cat.clone();
        cat_tier.id = "cat_tier".into();
        cat_tier.tier_id = Some("trade".into());
        cat_tier.percent_off_bp = Some(1500);
        let mut other = rule("other");
        other.product_id = Some("nut".into());
        other.unit_price_cents = Some(1);

        let rules = [all.clone(), cat.clone(), cat_tier.clone(), other];
        // A bigger discount for everyone does not beat the category rule.
        let q = price_for(&P, None, None, 1, 0, &rules).unwrap();
        assert_eq!(q.rule_id.as_deref(), Some("cat"));
        assert_eq!(q.unit_price_cents, 900);
        let q = price_for(&P, Some("trade"), Some("Trade"), 1, 0, &rules).unwrap();
        assert_eq!(q.rule_id.as_deref(), Some("cat_tier"));
        assert_eq!(q.unit_price_cents, 850);
        assert_eq!(q.explanation, "Trade tier, 15% off");

        let mut own = rule("own");
        own.product_id = Some("bolt".into());
        own.unit_price_cents = Some(990);
        let rules = [all, cat, cat_tier, own];
        let q = price_for(&P, Some("trade"), None, 1, 0, &rules).unwrap();
        assert_eq!(q.rule_id.as_deref(), Some("own"));
    }

    #[test]
    fn dates_and_ties() {
        let mut old = rule("old");
        old.percent_off_bp = Some(2000);
        old.valid_to = Some(100);
        let mut a = rule("a");
        a.unit_price_cents = Some(700);
        let mut b = rule("b");
        b.unit_price_cents = Some(650);
        let rules = [old, a, b];
        assert_eq!(
            price_for(&P, None, None, 1, 50, &rules)
                .unwrap()
                .unit_price_cents,
            650
        );
        let mut later = rule("later");
        later.unit_price_cents = Some(1);
        later.valid_from = Some(1000);
        assert_eq!(
            price_for(&P, None, None, 1, 999, &[later.clone()])
                .unwrap()
                .rule_id,
            None
        );
        assert_eq!(
            price_for(&P, None, None, 1, 1000, &[later])
                .unwrap()
                .rule_id
                .as_deref(),
            Some("later")
        );
    }

    #[test]
    fn huge_quantity_is_an_error_not_an_overflow() {
        assert!(price_for(&P, None, None, i64::MAX, 0, &[]).is_err());
    }

    #[test]
    fn percent_labels() {
        assert_eq!(percent_label(1000), "10%");
        assert_eq!(percent_label(1250), "12.5%");
        assert_eq!(percent_label(5), "0.05%");
    }
}
