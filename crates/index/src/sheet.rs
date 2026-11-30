//! Reads spreadsheets (xlsx, xlsm, xls, ods, csv) into plain text cells
//! and finds the header row, even under titles and blank rows.

use std::path::Path;

use calamine::{open_workbook_auto, Data, Reader};
use ps_core::{Error, Result};

/// How far down the header row may be.
const HEADER_SCAN_ROWS: usize = 20;
/// Hard cap on rows read per sheet.
pub const MAX_ROWS: usize = 50_000;

#[derive(Debug, Clone, PartialEq)]
pub struct SheetData {
    pub name: String,
    /// Spreadsheet row number of the header, 1 based.
    pub header_row: u32,
    pub headers: Vec<String>,
    /// Data rows under the header, each as wide as `headers`.
    pub rows: Vec<Vec<String>>,
    /// Spreadsheet row number of `rows[0]`.
    pub first_row: u32,
}

impl SheetData {
    /// Identifies the sheet's layout: its name and headers, not the file
    /// name, so a renamed copy of the same sheet still matches.
    pub fn fingerprint(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(self.name.trim().to_lowercase().as_bytes());
        for col in &self.headers {
            h.update(b"\0");
            h.update(col.trim().to_lowercase().as_bytes());
        }
        h.finalize().to_hex()[..32].to_string()
    }
}

pub fn is_spreadsheet(ext: &str) -> bool {
    matches!(ext, "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" | "csv")
}

fn cell_text(d: &Data) -> String {
    match d {
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        other => other.to_string().trim().to_string(),
    }
}

fn is_number(s: &str) -> bool {
    ps_core::money::parse_cents(s).is_some() || s.parse::<f64>().is_ok()
}

/// Turns raw rows into a sheet: picks the header row and pads every row.
pub fn from_rows(name: &str, raw: Vec<Vec<String>>, first_row_no: u32) -> Option<SheetData> {
    // The header is the row in the first few with the most text cells.
    let mut best: Option<(usize, usize)> = None;
    for (i, r) in raw.iter().take(HEADER_SCAN_ROWS).enumerate() {
        let score = r.iter().filter(|c| !c.is_empty() && !is_number(c)).count();
        if score >= 1 && best.is_none_or(|(_, s)| score > s) {
            best = Some((i, score));
        }
    }
    let (hi, _) = best?;
    let width = raw
        .iter()
        .map(|r| r.iter().rposition(|c| !c.is_empty()).map_or(0, |p| p + 1))
        .max()?;
    if width == 0 {
        return None;
    }
    let mut headers: Vec<String> = raw[hi].iter().take(width).cloned().collect();
    headers.resize(width, String::new());
    for (i, h) in headers.iter_mut().enumerate() {
        if h.is_empty() {
            *h = format!("Column {}", i + 1);
        }
    }
    let mut rows = Vec::new();
    for r in raw.iter().skip(hi + 1).take(MAX_ROWS) {
        let mut r: Vec<String> = r.iter().take(width).cloned().collect();
        r.resize(width, String::new());
        rows.push(r);
    }
    // Trailing blank rows are noise.
    while rows.last().is_some_and(|r| r.iter().all(|c| c.is_empty())) {
        rows.pop();
    }
    Some(SheetData {
        name: name.to_string(),
        header_row: first_row_no + hi as u32,
        headers,
        rows,
        first_row: first_row_no + hi as u32 + 1,
    })
}

fn read_csv(path: &Path) -> Result<Vec<SheetData>> {
    let bytes = std::fs::read(path)?;
    // Excel on Windows often saves CSV with a byte order mark.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(bytes);
    let mut raw = Vec::new();
    for rec in rdr.records().take(MAX_ROWS + HEADER_SCAN_ROWS) {
        let rec = rec.map_err(|e| Error::Invalid(format!("could not read the CSV file: {e}")))?;
        raw.push(rec.iter().map(|c| c.trim().to_string()).collect());
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Sheet1".into());
    Ok(from_rows(&name, raw, 1).into_iter().collect())
}

/// Reads every sheet with data. Blocking: call it from a blocking thread.
pub fn read_workbook(path: &Path) -> Result<Vec<SheetData>> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !is_spreadsheet(&ext) {
        return Err(Error::Invalid(
            "pick an Excel, OpenDocument or CSV file".into(),
        ));
    }
    if ext == "csv" {
        return read_csv(path);
    }
    let mut wb = open_workbook_auto(path)
        .map_err(|e| Error::Invalid(format!("could not open the spreadsheet: {e}")))?;
    let mut out = Vec::new();
    for name in wb.sheet_names() {
        let range = match wb.worksheet_range(&name) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(sheet = %name, error = %e, "skipping unreadable sheet");
                continue;
            }
        };
        let first_row_no = range.start().map(|(r, _)| r + 1).unwrap_or(1);
        let raw: Vec<Vec<String>> = range
            .rows()
            .take(MAX_ROWS + HEADER_SCAN_ROWS)
            .map(|r| r.iter().map(cell_text).collect())
            .collect();
        if let Some(s) = from_rows(&name, raw, first_row_no) {
            out.push(s);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn finds_header_under_a_title() {
        let raw = vec![
            r(&["Price list 2026"]),
            r(&[]),
            r(&["SKU", "Name", "", "Price"]),
            r(&["A1", "Bolt", "", "1.20", ""]),
            r(&["A2", "Nut"]),
            r(&[]),
        ];
        let s = from_rows("Sheet1", raw, 1).unwrap();
        assert_eq!(s.header_row, 3);
        assert_eq!(s.first_row, 4);
        assert_eq!(s.headers, r(&["SKU", "Name", "Column 3", "Price"]));
        assert_eq!(s.rows.len(), 2);
        assert_eq!(s.rows[1], r(&["A2", "Nut", "", ""]));
    }

    #[test]
    fn numbers_do_not_count_as_headers() {
        let raw = vec![
            r(&["1", "2", "3"]),
            r(&["Code", "Qty", "Note"]),
            r(&["X", "4", "ok"]),
        ];
        assert_eq!(from_rows("S", raw, 1).unwrap().header_row, 2);
        assert!(from_rows("S", vec![r(&["1", "2"])], 1).is_none());
        assert!(from_rows("S", vec![], 1).is_none());
    }

    #[test]
    fn fingerprint_ignores_case_and_data() {
        let a = from_rows("Items", vec![r(&["SKU", "Price"]), r(&["A", "1"])], 1).unwrap();
        let b = from_rows("items", vec![r(&["sku", "price"]), r(&["B", "2"])], 1).unwrap();
        let c = from_rows("items", vec![r(&["sku", "cost"])], 1).unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_ne!(a.fingerprint(), c.fingerprint());
    }

    #[test]
    fn reads_csv_with_bom() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("stock.csv");
        std::fs::write(&p, "\u{feff}SKU,Qty\nA1,\"1,200\"\nA2,5\n").unwrap();
        let s = read_workbook(&p).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].name, "stock");
        assert_eq!(s[0].headers, r(&["SKU", "Qty"]));
        assert_eq!(s[0].rows[0], r(&["A1", "1,200"]));
        assert!(read_workbook(&dir.path().join("x.txt")).is_err());
    }

    #[test]
    fn reads_xlsx_with_title_rows() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("book.xlsx");
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet().set_name("Products").unwrap();
        ws.write_string(0, 1, "ACME price list").unwrap();
        for (c, h) in ["SKU", "Name", "Price"].iter().enumerate() {
            ws.write_string(2, 1 + c as u16, *h).unwrap();
        }
        ws.write_string(3, 1, "BLT-M8").unwrap();
        ws.write_string(3, 2, "M8 bolt").unwrap();
        ws.write_number(3, 3, 1.09).unwrap();
        ws.write_number(4, 1, 1200.0).unwrap();
        wb.add_worksheet().set_name("Empty").unwrap();
        wb.save(&p).unwrap();

        let sheets = read_workbook(&p).unwrap();
        assert_eq!(sheets.len(), 1, "the empty sheet is left out");
        let s = &sheets[0];
        assert_eq!(s.name, "Products");
        assert_eq!(s.header_row, 3);
        assert_eq!(s.first_row, 4);
        assert_eq!(s.headers, r(&["SKU", "Name", "Price"]));
        assert_eq!(s.rows[0], r(&["BLT-M8", "M8 bolt", "1.09"]));
        assert_eq!(s.rows[1][0], "1200");
    }
}
