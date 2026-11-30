//! Money as integer minor units (SGD cents). No floats touch a price.

/// Parses a price the way people type it in a spreadsheet: `12.5`,
/// `S$1,200.00`, `SGD 99`, `$0.75`. Returns cents. More than two decimals
/// round half up. Returns `None` for anything that is not one plain
/// non negative amount, such as `12.50 / box` or `-3`.
pub fn parse_cents(input: &str) -> Option<i64> {
    let mut s = input.trim().to_ascii_uppercase();
    for prefix in ["SGD", "S$", "$"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start().to_string();
        }
    }
    if let Some(rest) = s.strip_suffix("SGD") {
        s = rest.trim_end().to_string();
    }
    let s: String = s.chars().filter(|c| *c != ',' && *c != ' ').collect();
    if s.is_empty() {
        return None;
    }
    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => (w, f),
        None => (s.as_str(), ""),
    };
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    if !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let digits: Vec<i64> = frac.bytes().map(|b| (b - b'0') as i64).collect();
    let mut cents = digits.first().copied().unwrap_or(0) * 10 + digits.get(1).copied().unwrap_or(0);
    if digits.get(2).copied().unwrap_or(0) >= 5 {
        cents += 1;
    }
    whole.checked_mul(100)?.checked_add(cents)
}

/// Parses a whole quantity such as `200`, `1,000` or `12.0`. Fractions
/// other than `.0` are refused, because stock counts whole units.
pub fn parse_qty(input: &str) -> Option<i64> {
    let s: String = input.trim().chars().filter(|c| *c != ',').collect();
    let s = s.strip_suffix(".0").unwrap_or(&s);
    let neg = s.starts_with('-');
    let digits = s.trim_start_matches('-');
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    Some(if neg { -n } else { n })
}

/// `123456` becomes `1,234.56`.
pub fn format_cents(cents: i64) -> String {
    let neg = cents < 0;
    let c = cents.unsigned_abs();
    let whole = (c / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{}{grouped}.{:02}", if neg { "-" } else { "" }, c % 100)
}

/// `a * num / den`, rounded half up, without overflow for any price.
fn mul_div_round(a: i64, num: i64, den: i64) -> i64 {
    let v = (a as i128 * num as i128 * 2 + den as i128) / (den as i128 * 2);
    v as i64
}

/// Takes a percentage off, given in basis points (5% = 500).
pub fn percent_off(cents: i64, bp: u32) -> i64 {
    let bp = bp.min(10_000) as i64;
    mul_div_round(cents, 10_000 - bp, 10_000)
}

/// Turns a GST inclusive price into the price before GST.
pub fn remove_gst(cents_incl: i64, rate_bp: u32) -> i64 {
    mul_div_round(cents_incl, 10_000, 10_000 + rate_bp as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_spreadsheet_prices() {
        assert_eq!(parse_cents("12.5"), Some(1250));
        assert_eq!(parse_cents("S$1,200.00"), Some(120_000));
        assert_eq!(parse_cents("SGD 99"), Some(9900));
        assert_eq!(parse_cents("$0.75"), Some(75));
        assert_eq!(parse_cents(".5"), Some(50));
        assert_eq!(parse_cents("1.005"), Some(101));
        assert_eq!(parse_cents("1.004"), Some(100));
        assert_eq!(parse_cents("99 SGD"), Some(9900));
        assert_eq!(parse_cents("12.50 / box"), None);
        assert_eq!(parse_cents("-3"), None);
        assert_eq!(parse_cents(""), None);
        assert_eq!(parse_cents("."), None);
        assert_eq!(parse_cents("abc"), None);
    }

    #[test]
    fn parses_quantities() {
        assert_eq!(parse_qty("1,000"), Some(1000));
        assert_eq!(parse_qty("12.0"), Some(12));
        assert_eq!(parse_qty("-4"), Some(-4));
        assert_eq!(parse_qty("2.5"), None);
        assert_eq!(parse_qty("ten"), None);
    }

    #[test]
    fn formats_cents() {
        assert_eq!(format_cents(123_456), "1,234.56");
        assert_eq!(format_cents(5), "0.05");
        assert_eq!(format_cents(-100_000), "-1,000.00");
    }

    #[test]
    fn percent_and_gst_round_half_up() {
        assert_eq!(percent_off(1000, 1000), 900);
        assert_eq!(percent_off(999, 1250), 874); // 874.125
        assert_eq!(percent_off(1, 5000), 1); // 0.5 rounds up
        assert_eq!(percent_off(1000, 20_000), 0);
        assert_eq!(remove_gst(10_900, 900), 10_000);
        assert_eq!(remove_gst(1_000, 900), 917); // 917.43
    }
}
