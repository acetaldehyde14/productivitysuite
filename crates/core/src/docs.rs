//! Quotes and invoices as editable data.
//!
//! An uploaded PDF is read once into a [`DocData`]. After that the data is
//! the document: edits change the data and the PDF is laid out again.
//!
//! Money follows the rest of the app. Amounts are integer minor units
//! (cents) of the document's currency, and every line total, the GST and
//! the grand total are computed here in Rust. The AI never sets a total. A
//! unit price from the AI is only accepted when the same amount appears
//! in what the user typed, or in the uploaded file itself; see
//! [`apply_ops`] and [`amounts_in`].

use regex::Regex;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::OnceLock;

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DocKind {
    Quote,
    Invoice,
}

impl DocKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DocKind::Quote => "quote",
            DocKind::Invoice => "invoice",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "quote" | "quotation" => Some(DocKind::Quote),
            "invoice" | "tax invoice" => Some(DocKind::Invoice),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DocKind::Quote => "Quote",
            DocKind::Invoice => "Invoice",
        }
    }
}

/// A company or customer: a name and address lines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(default, rename_all = "camelCase")]
pub struct Party {
    pub name: String,
    pub lines: Vec<String>,
}

/// One label and value in the details block, such as "Payment: 30 days NET".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InfoRow {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocLine {
    pub part_no: String,
    pub description: String,
    #[specta(type = f64)]
    pub qty: i64,
    pub uom: String,
    /// Minor units (cents) of the document currency.
    #[specta(type = f64)]
    pub unit_price: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocData {
    pub kind: DocKind,
    /// The company sending the document: name, then address lines.
    pub company: Party,
    /// ISO date, `YYYY-MM-DD`.
    pub date: String,
    pub customer: Party,
    pub attn: String,
    pub number: String,
    /// ISO 4217 code, such as EUR or SGD.
    pub currency: String,
    /// Payment terms, validity, lead time and the like, in order.
    pub info: Vec<InfoRow>,
    /// The line above the table, such as "We are pleased to quote the following."
    pub intro: String,
    pub lines: Vec<DocLine>,
    /// GST in basis points (9% is 900). `None` shows no GST line.
    pub gst_rate_bp: Option<u32>,
    pub notes: String,
    /// Bottom right, such as "Submitted by Alex Tan".
    pub footer: String,
}

/// Totals, all computed in Rust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    #[specta(type = Vec<f64>)]
    pub line_totals: Vec<i64>,
    #[specta(type = f64)]
    pub subtotal: i64,
    #[specta(type = f64)]
    pub gst: i64,
    #[specta(type = f64)]
    pub total: i64,
}

const MAX_LINES: usize = 200;
const MAX_QTY: i64 = 1_000_000_000;
const MAX_PRICE: i64 = 1_000_000_000_000;
const MAX_TEXT: usize = 2_000;

fn clean(s: &str, max: usize) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect();
    s.trim().chars().take(max).collect()
}

fn clean_lines(v: &[String]) -> Vec<String> {
    v.iter()
        .flat_map(|l| l.split('\n'))
        .map(|l| clean(l, 200))
        .filter(|l| !l.is_empty())
        .take(8)
        .collect()
}

fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| s[r].parse::<u32>().ok();
    matches!(
        (num(0..4), num(5..7), num(8..10)),
        (Some(y), Some(m), Some(d)) if (1900..=2200).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)
    )
}

impl DocData {
    /// Trims text and checks limits. Returns the cleaned copy.
    pub fn validated(&self) -> Result<Self> {
        let mut d = self.clone();
        d.company.name = clean(&d.company.name, 200);
        d.company.lines = clean_lines(&d.company.lines);
        d.customer.name = clean(&d.customer.name, 200);
        d.customer.lines = clean_lines(&d.customer.lines);
        d.attn = clean(&d.attn, 200);
        d.number = clean(&d.number, 60);
        d.currency = d.currency.trim().to_ascii_uppercase();
        d.intro = clean(&d.intro, MAX_TEXT);
        d.notes = clean(&d.notes, MAX_TEXT);
        d.footer = clean(&d.footer, 200);
        d.date = d.date.trim().to_string();
        d.info = d
            .info
            .iter()
            .map(|r| InfoRow {
                label: clean(&r.label, 60),
                value: clean(&r.value, 200),
            })
            .filter(|r| !r.label.is_empty())
            .take(12)
            .collect();
        if d.currency.len() != 3 || !d.currency.chars().all(|c| c.is_ascii_uppercase()) {
            return Err(Error::Invalid(
                "the currency must be a 3 letter code such as EUR or SGD".into(),
            ));
        }
        if !valid_date(&d.date) {
            return Err(Error::Invalid(
                "the date must be a real date (YYYY-MM-DD)".into(),
            ));
        }
        if d.lines.len() > MAX_LINES {
            return Err(Error::Invalid(format!(
                "a document can have at most {MAX_LINES} lines"
            )));
        }
        for (i, l) in d.lines.iter_mut().enumerate() {
            l.part_no = clean(&l.part_no, 60);
            l.description = clean(&l.description, 500);
            l.uom = clean(&l.uom, 12);
            if !(1..=MAX_QTY).contains(&l.qty) {
                return Err(Error::Invalid(format!(
                    "line {} needs a quantity of at least 1",
                    i + 1
                )));
            }
            if !(0..=MAX_PRICE).contains(&l.unit_price) {
                return Err(Error::Invalid(format!(
                    "line {} has a price out of range",
                    i + 1
                )));
            }
        }
        if let Some(bp) = d.gst_rate_bp {
            if bp > 10_000 {
                return Err(Error::Invalid("GST cannot be above 100%".into()));
            }
        }
        Ok(d)
    }

    /// Line totals, subtotal, GST and total. GST rounds half up to the cent.
    pub fn totals(&self) -> Result<Totals> {
        let overflow = || Error::Invalid("the amounts are too large".into());
        let mut line_totals = Vec::with_capacity(self.lines.len());
        let mut subtotal: i64 = 0;
        for l in &self.lines {
            let t = l.unit_price.checked_mul(l.qty).ok_or_else(overflow)?;
            subtotal = subtotal.checked_add(t).ok_or_else(overflow)?;
            line_totals.push(t);
        }
        let gst = match self.gst_rate_bp {
            Some(bp) => {
                let x = (subtotal as i128) * (bp as i128);
                ((x + 5_000) / 10_000) as i64
            }
            None => 0,
        };
        Ok(Totals {
            line_totals,
            subtotal,
            gst,
            total: subtotal.checked_add(gst).ok_or_else(overflow)?,
        })
    }

    /// A short title for lists, such as "Quote 260100001 · Acme Semiconductor Pte. Ltd.".
    pub fn title(&self) -> String {
        let mut t = self.kind.label().to_string();
        if !self.number.is_empty() {
            t.push(' ');
            t.push_str(&self.number);
        }
        if !self.customer.name.is_empty() {
            t.push_str(" · ");
            t.push_str(&self.customer.name);
        }
        t
    }
}

// ---- money text ----

fn symbol(currency: &str) -> &str {
    match currency {
        "EUR" => "€",
        "SGD" => "S$",
        "USD" => "US$",
        "GBP" => "£",
        "JPY" => "¥",
        "CNY" => "CN¥",
        "MYR" => "RM",
        _ => currency,
    }
}

/// `€ 1,951.03`. Two decimals for every currency the app uses.
pub fn format_money(minor: i64, currency: &str) -> String {
    let neg = minor < 0;
    let m = minor.unsigned_abs();
    let whole = (m / 100).to_string();
    // Groups of three from the right: 1951 -> 1,951.
    let digits: Vec<char> = whole.chars().collect();
    let grouped = digits
        .rchunks(3)
        .rev()
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{}{} {grouped}.{:02}",
        if neg { "-" } else { "" },
        symbol(currency),
        m % 100
    )
}

/// Reads an amount such as `1,951.03`, `€1951`, `EUR 12.5` or `0.75` into
/// minor units. More than two decimals round half up. `None` for anything
/// that is not one plain non negative amount.
pub fn parse_amount(input: &str) -> Option<i64> {
    let s: String = input
        .trim()
        .chars()
        .filter(|c| !c.is_alphabetic() && !"$€£¥ ,'".contains(*c))
        .collect();
    if s.is_empty() || s.starts_with('-') {
        return None;
    }
    let (whole, frac) = s.split_once('.').unwrap_or((&s, ""));
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    if !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let w: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let d: Vec<i64> = frac.bytes().map(|b| (b - b'0') as i64).collect();
    let mut cents = d.first().copied().unwrap_or(0) * 10 + d.get(1).copied().unwrap_or(0);
    if d.get(2).copied().unwrap_or(0) >= 5 {
        cents += 1;
    }
    w.checked_mul(100)?.checked_add(cents)
}

/// Every amount written in `text`, in minor units. `1,951.03`, `1951.03`
/// and `€1,951` all count. Used to check that a price the AI proposes was
/// really given by the user or printed in the uploaded file.
pub fn amounts_in(text: &str) -> Vec<i64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\d[\d,]*(?:\.\d+)?").expect("valid pattern"));
    re.find_iter(text)
        .filter_map(|m| parse_amount(m.as_str()))
        .collect()
}

/// `2026-03-05` as `5 Mar 2026`, with the day's suffix split out so the
/// layout can raise it: `("5", "th", "Mar 2026")`.
pub fn date_parts(iso: &str) -> (String, String, String) {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if !valid_date(iso) {
        return (iso.to_string(), String::new(), String::new());
    }
    let day: u32 = iso[8..10].parse().unwrap_or(1);
    let month = MONTHS[(iso[5..7].parse::<usize>().unwrap_or(1) - 1).min(11)];
    let suffix = match (day % 10, day % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    (
        day.to_string(),
        suffix.into(),
        format!("{month} {}", &iso[0..4]),
    )
}

// ---- edits ----

/// One change the AI proposes from a plain language instruction. Rust
/// applies it, checks it and recomputes every total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditOp {
    /// `field` is one of: kind, company_name, company_lines, customer_name,
    /// customer_lines, attn, number, date, currency, intro, notes, footer.
    /// Lines fields take `\n` separated text.
    Set {
        field: String,
        value: String,
    },
    /// Adds or replaces a details row such as Payment or Lead-time.
    SetInfo {
        label: String,
        value: String,
    },
    RemoveInfo {
        label: String,
    },
    AddLine {
        part_no: String,
        description: String,
        #[specta(type = f64)]
        qty: i64,
        uom: String,
        /// As written, such as "2,000.00". Checked against the instruction.
        unit_price: Option<String>,
    },
    /// `index` counts from 1. Missing fields stay as they are.
    UpdateLine {
        #[specta(type = f64)]
        index: i64,
        part_no: Option<String>,
        description: Option<String>,
        #[specta(type = f64)]
        qty: Option<i64>,
        uom: Option<String>,
        unit_price: Option<String>,
    },
    RemoveLine {
        #[specta(type = f64)]
        index: i64,
    },
    /// A percentage such as "9", or empty to take GST off.
    SetGst {
        percent: String,
    },
}

/// The result of applying edits: the new data, what changed in words, and
/// anything the user should check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub data: DocData,
    pub changes: Vec<String>,
    pub warnings: Vec<String>,
}

fn line_label(i: usize, l: &DocLine) -> String {
    if l.part_no.is_empty() {
        format!("line {}", i + 1)
    } else {
        format!("line {} ({})", i + 1, l.part_no)
    }
}

/// Applies `ops` to a copy of `doc`. A price is only taken when the same
/// amount appears in `allowed_text` (the user's instruction); otherwise the
/// edit keeps the old price, or 0 for a new line, and says so in
/// `warnings`. The result is validated.
pub fn apply_ops(doc: &DocData, ops: &[EditOp], allowed_text: &str) -> Result<Applied> {
    let allowed = amounts_in(allowed_text);
    let mut d = doc.clone();
    let mut changes = vec![];
    let mut warnings = vec![];
    let cur = doc.currency.clone();

    let price = |raw: &Option<String>, what: &str, warnings: &mut Vec<String>| -> Option<i64> {
        let raw = raw.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        match parse_amount(raw) {
            Some(p) if allowed.contains(&p) => Some(p),
            Some(p) => {
                warnings.push(format!(
                    "Left the price of {what} unchanged: {} was not in your instruction. Type the price to set it.",
                    format_money(p, &cur)
                ));
                None
            }
            None => {
                warnings.push(format!("Could not read the price \"{raw}\" for {what}."));
                None
            }
        }
    };

    for op in ops {
        match op {
            EditOp::Set { field, value } => {
                let v = value.trim().to_string();
                let lines = || {
                    v.split('\n')
                        .map(|s| s.trim().to_string())
                        .collect::<Vec<_>>()
                };
                let (name, ok) = match field.as_str() {
                    "kind" => match DocKind::parse(&v) {
                        Some(k) => {
                            d.kind = k;
                            ("type", true)
                        }
                        None => ("type", false),
                    },
                    "company_name" => {
                        d.company.name = v.clone();
                        ("company name", true)
                    }
                    "company_lines" => {
                        d.company.lines = lines();
                        ("company address", true)
                    }
                    "customer_name" => {
                        d.customer.name = v.clone();
                        ("customer", true)
                    }
                    "customer_lines" => {
                        d.customer.lines = lines();
                        ("customer address", true)
                    }
                    "attn" => {
                        d.attn = v.clone();
                        ("attention", true)
                    }
                    "number" => {
                        d.number = v.clone();
                        ("number", true)
                    }
                    "date" => {
                        d.date = v.clone();
                        ("date", true)
                    }
                    "currency" => {
                        d.currency = v.to_ascii_uppercase();
                        warnings.push(
                            "The currency changed. Prices were not converted; check them.".into(),
                        );
                        ("currency", true)
                    }
                    "intro" => {
                        d.intro = v.clone();
                        ("intro line", true)
                    }
                    "notes" => {
                        d.notes = v.clone();
                        ("notes", true)
                    }
                    "footer" => {
                        d.footer = v.clone();
                        ("footer", true)
                    }
                    _ => ("", false),
                };
                if ok {
                    changes.push(format!("Set the {name} to \"{}\".", v.replace('\n', ", ")));
                } else {
                    warnings.push(format!("Skipped a change to an unknown field \"{field}\"."));
                }
            }
            EditOp::SetInfo { label, value } => {
                let key = label.trim().trim_end_matches(':').trim().to_string();
                match d
                    .info
                    .iter_mut()
                    .find(|r| r.label.eq_ignore_ascii_case(&key))
                {
                    Some(r) => r.value = value.trim().to_string(),
                    None => d.info.push(InfoRow {
                        label: key.clone(),
                        value: value.trim().to_string(),
                    }),
                }
                changes.push(format!("Set {key} to \"{}\".", value.trim()));
            }
            EditOp::RemoveInfo { label } => {
                let key = label.trim().trim_end_matches(':').trim();
                let before = d.info.len();
                d.info.retain(|r| !r.label.eq_ignore_ascii_case(key));
                if d.info.len() < before {
                    changes.push(format!("Removed {key}."));
                }
            }
            EditOp::AddLine {
                part_no,
                description,
                qty,
                uom,
                unit_price,
            } => {
                let what = if part_no.trim().is_empty() {
                    "the new line".to_string()
                } else {
                    part_no.trim().to_string()
                };
                let p = price(unit_price, &what, &mut warnings);
                if p.is_none() {
                    warnings.push(format!(
                        "{what} has no price yet. Tell me the price to fill it in."
                    ));
                }
                let line = DocLine {
                    part_no: part_no.trim().into(),
                    description: description.trim().into(),
                    qty: *qty,
                    uom: if uom.trim().is_empty() {
                        "EA".into()
                    } else {
                        uom.trim().into()
                    },
                    unit_price: p.unwrap_or(0),
                };
                changes.push(format!(
                    "Added {} × {} at {} each.",
                    line.qty,
                    if line.description.is_empty() {
                        &what
                    } else {
                        &line.description
                    },
                    format_money(line.unit_price, &d.currency)
                ));
                d.lines.push(line);
            }
            EditOp::UpdateLine {
                index,
                part_no,
                description,
                qty,
                uom,
                unit_price,
            } => {
                let Some(i) = usize::try_from(*index)
                    .ok()
                    .and_then(|i| i.checked_sub(1))
                    .filter(|i| *i < d.lines.len())
                else {
                    warnings.push(format!("There is no line {index}."));
                    continue;
                };
                let label = line_label(i, &d.lines[i]);
                let p = price(unit_price, &label, &mut warnings);
                let l = &mut d.lines[i];
                if let Some(v) = part_no {
                    l.part_no = v.trim().into();
                    changes.push(format!("Set the part number of {label} to {}.", v.trim()));
                }
                if let Some(v) = description {
                    l.description = v.trim().into();
                    changes.push(format!(
                        "Set the description of {label} to \"{}\".",
                        v.trim()
                    ));
                }
                if let Some(q) = qty {
                    l.qty = *q;
                    changes.push(format!("Set the quantity of {label} to {q}."));
                }
                if let Some(v) = uom {
                    l.uom = v.trim().into();
                    changes.push(format!("Set the unit of {label} to {}.", v.trim()));
                }
                if let Some(p) = p {
                    changes.push(format!(
                        "Set the unit price of {label} from {} to {}.",
                        format_money(l.unit_price, &d.currency),
                        format_money(p, &d.currency)
                    ));
                    l.unit_price = p;
                }
            }
            EditOp::RemoveLine { index } => {
                match usize::try_from(*index)
                    .ok()
                    .and_then(|i| i.checked_sub(1))
                    .filter(|i| *i < d.lines.len())
                {
                    Some(i) => {
                        changes.push(format!("Removed {}.", line_label(i, &d.lines[i])));
                        d.lines.remove(i);
                    }
                    None => warnings.push(format!("There is no line {index} to remove.")),
                }
            }
            EditOp::SetGst { percent } => {
                let p = percent.trim().trim_end_matches('%').trim();
                if p.is_empty() {
                    d.gst_rate_bp = None;
                    changes.push("Took GST off.".into());
                    continue;
                }
                // Same rule as prices: the rate must be in the instruction.
                match parse_amount(p) {
                    Some(bp) if allowed.contains(&bp) && bp <= 10_000 => {
                        d.gst_rate_bp = Some(bp as u32);
                        changes.push(format!("Set GST to {p}%."));
                    }
                    _ => warnings.push(format!(
                        "Left GST unchanged: {p}% was not in your instruction."
                    )),
                }
            }
        }
    }
    let data = d.validated()?;
    Ok(Applied {
        data,
        changes,
        warnings,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample() -> DocData {
        DocData {
            kind: DocKind::Quote,
            company: Party {
                name: "Example Trading Pte Ltd".into(),
                lines: vec![
                    "10 Sample Crescent #03-26".into(),
                    "Sample TechPark".into(),
                    "Singapore 100002".into(),
                    "Co. Reg./GST Reg. 200000000X".into(),
                ],
            },
            date: "2026-03-05".into(),
            customer: Party {
                name: "Acme Semiconductor Pte. Ltd.".into(),
                lines: vec!["1 Example Road".into(), "Singapore 100001".into()],
            },
            attn: "Ms Lim Mei Hua".into(),
            number: "260100001".into(),
            currency: "EUR".into(),
            info: vec![
                InfoRow {
                    label: "Payment".into(),
                    value: "30 days NET".into(),
                },
                InfoRow {
                    label: "Validity".into(),
                    value: "End Dec 2026".into(),
                },
                InfoRow {
                    label: "Lead-time".into(),
                    value: "13 ~ 18 Weeks ARO".into(),
                },
            ],
            intro: "We are pleased to quote the following.".into(),
            lines: vec![DocLine {
                part_no: "10001".into(),
                description: "WIDGET, 1/2\" STROKE, LONG +5mm, v2".into(),
                qty: 1,
                uom: "EA".into(),
                unit_price: 195_103,
            }],
            gst_rate_bp: None,
            notes: String::new(),
            footer: "Submitted by Alex Tan".into(),
        }
    }

    #[test]
    fn totals_are_exact_and_gst_rounds_half_up() {
        let mut d = sample();
        d.lines.push(DocLine {
            part_no: "10002".into(),
            description: "x".into(),
            qty: 3,
            uom: "EA".into(),
            unit_price: 1_005,
        });
        let t = d.totals().unwrap();
        assert_eq!(t.line_totals, vec![195_103, 3_015]);
        assert_eq!(t.subtotal, 198_118);
        assert_eq!(t.gst, 0);
        d.gst_rate_bp = Some(900);
        let t = d.totals().unwrap();
        // 198118 * 9% = 17830.62 -> 17831
        assert_eq!(t.gst, 17_831);
        assert_eq!(t.total, 215_949);
    }

    #[test]
    fn money_text() {
        assert_eq!(format_money(195_103, "EUR"), "€ 1,951.03");
        assert_eq!(format_money(100_000_000, "SGD"), "S$ 1,000,000.00");
        assert_eq!(format_money(5, "XYZ"), "XYZ 0.05");
        assert_eq!(parse_amount("€ 1,951.03"), Some(195_103));
        assert_eq!(parse_amount("2000"), Some(200_000));
        assert_eq!(parse_amount("0.125"), Some(13));
        assert_eq!(parse_amount("-3"), None);
        assert_eq!(parse_amount("abc"), None);
        assert_eq!(
            amounts_in("make it 2,000 each, qty 5, was €1951.03"),
            vec![200_000, 500, 195_103]
        );
        assert_eq!(
            date_parts("2026-03-05"),
            ("5".into(), "th".into(), "Mar 2026".into())
        );
        assert_eq!(date_parts("2026-11-22").1, "nd");
        assert_eq!(date_parts("2026-11-12").1, "th");
    }

    #[test]
    fn validation() {
        assert!(sample().validated().is_ok());
        let mut d = sample();
        d.currency = "euro".into();
        assert!(d.validated().is_err());
        let mut d = sample();
        d.date = "5th Mar".into();
        assert!(d.validated().is_err());
        let mut d = sample();
        d.lines[0].qty = 0;
        assert!(d.validated().is_err());
        let mut d = sample();
        d.company.lines = vec!["a\nb".into(), " ".into()];
        assert_eq!(d.validated().unwrap().company.lines, vec!["a", "b"]);
    }

    #[test]
    fn address_and_detail_edits() {
        let ops = vec![
            EditOp::Set {
                field: "company_lines".into(),
                value: "10 Sample Crescent #03-27\nSample TechPark\nSingapore 100002\nCo. Reg./GST Reg. 200000000X".into(),
            },
            EditOp::SetInfo {
                label: "Lead-time:".into(),
                value: "8 weeks".into(),
            },
            EditOp::RemoveInfo {
                label: "validity".into(),
            },
            EditOp::Set {
                field: "bogus".into(),
                value: "x".into(),
            },
        ];
        let a = apply_ops(&sample(), &ops, "change our address to #03-27").unwrap();
        assert_eq!(a.data.company.lines[0], "10 Sample Crescent #03-27");
        assert_eq!(a.data.info.len(), 2);
        assert_eq!(a.data.info[1].value, "8 weeks");
        assert_eq!(a.changes.len(), 3);
        assert_eq!(a.warnings.len(), 1);
    }

    #[test]
    fn prices_only_come_from_the_instruction() {
        let ops = vec![
            EditOp::UpdateLine {
                index: 1,
                part_no: None,
                description: None,
                qty: Some(4),
                uom: None,
                unit_price: Some("1,800.00".into()),
            },
            EditOp::AddLine {
                part_no: "10002".into(),
                description: "Bellow".into(),
                qty: 2,
                uom: String::new(),
                unit_price: Some("2000".into()),
            },
        ];
        // Both prices typed by the user.
        let a = apply_ops(
            &sample(),
            &ops,
            "qty 4 at €1,800 and add 2 x 10002 at 2,000",
        )
        .unwrap();
        assert_eq!(a.data.lines[0].unit_price, 180_000);
        assert_eq!(a.data.lines[0].qty, 4);
        assert_eq!(a.data.lines[1].unit_price, 200_000);
        assert_eq!(a.data.lines[1].uom, "EA");
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        assert_eq!(a.data.totals().unwrap().subtotal, 4 * 180_000 + 2 * 200_000);

        // The model made the prices up: they are not taken.
        let a = apply_ops(&sample(), &ops, "make it 4 and add the bellow").unwrap();
        assert_eq!(a.data.lines[0].unit_price, 195_103);
        assert_eq!(a.data.lines[0].qty, 4);
        assert_eq!(a.data.lines[1].unit_price, 0);
        assert!(a.warnings.len() >= 2);
    }

    #[test]
    fn line_removal_gst_and_bad_indexes() {
        let ops = vec![
            EditOp::RemoveLine { index: 5 },
            EditOp::SetGst {
                percent: "9%".into(),
            },
            EditOp::UpdateLine {
                index: 0,
                part_no: None,
                description: None,
                qty: Some(2),
                uom: None,
                unit_price: None,
            },
        ];
        let a = apply_ops(&sample(), &ops, "add 9% GST").unwrap();
        assert_eq!(a.data.gst_rate_bp, Some(900));
        assert_eq!(a.warnings.len(), 2);
        let a = apply_ops(
            &sample(),
            &[EditOp::SetGst {
                percent: "9".into(),
            }],
            "add GST",
        )
        .unwrap();
        assert_eq!(a.data.gst_rate_bp, None);
        let a = apply_ops(&sample(), &[EditOp::RemoveLine { index: 1 }], "").unwrap();
        assert!(a.data.lines.is_empty());
    }
}
