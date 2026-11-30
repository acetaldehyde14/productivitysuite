//! Pulls plain text out of the file types the index reads.
//!
//! Everything here is blocking and runs on a blocking thread. Parsers for
//! odd PDFs can panic, so callers go through [`extract`], which catches it.

use std::io::Read;
use std::path::Path;

use crate::sheet;

/// Files bigger than this are left out.
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

pub fn is_supported(ext: &str) -> bool {
    matches!(ext, "pdf" | "docx" | "txt" | "md" | "csv") || sheet::is_spreadsheet(ext)
}

/// Text of one page, or of the whole file for types without pages.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub page: Option<u32>,
    pub text: String,
}

/// Extracts text. Never panics: a parser panic becomes an error.
pub fn extract(path: &Path, ext: &str, bytes: &[u8]) -> Result<Vec<Page>, String> {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        extract_inner(path, ext, bytes)
    }));
    match r {
        Ok(r) => r,
        Err(_) => Err("the file could not be read".into()),
    }
}

fn extract_inner(path: &Path, ext: &str, bytes: &[u8]) -> Result<Vec<Page>, String> {
    match ext {
        "txt" | "md" => Ok(vec![Page {
            page: None,
            text: String::from_utf8_lossy(bytes).into_owned(),
        }]),
        "pdf" => {
            let pages = pdf_extract::extract_text_from_mem_by_pages(bytes)
                .map_err(|e| format!("could not read the PDF: {e}"))?;
            Ok(pages
                .into_iter()
                .enumerate()
                .map(|(i, text)| Page {
                    page: Some(i as u32 + 1),
                    text,
                })
                .collect())
        }
        "docx" => docx_text(bytes).map(|text| vec![Page { page: None, text }]),
        e if sheet::is_spreadsheet(e) => {
            let sheets = sheet::read_workbook(path).map_err(|e| e.to_string())?;
            Ok(sheets
                .into_iter()
                .map(|s| {
                    // One line per row, "Header: value" pairs, so a chunk
                    // makes sense on its own.
                    let mut text = format!("Sheet {}\n", s.name);
                    for row in &s.rows {
                        let line: Vec<String> = s
                            .headers
                            .iter()
                            .zip(row)
                            .filter(|(_, v)| !v.is_empty())
                            .map(|(h, v)| format!("{h}: {v}"))
                            .collect();
                        if !line.is_empty() {
                            text.push_str(&line.join(", "));
                            text.push('\n');
                        }
                    }
                    Page { page: None, text }
                })
                .collect())
        }
        _ => Err("this file type is not indexed".into()),
    }
}

/// Text of a Word document: the `<w:t>` runs of `word/document.xml`, with
/// a line break per paragraph.
pub fn docx_text(bytes: &[u8]) -> Result<String, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|_| "this is not a Word document".to_string())?;
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .map_err(|_| "this Word document has no text".to_string())?
        .take(64 * 1024 * 1024)
        .read_to_string(&mut xml)
        .map_err(|e| format!("could not read the Word document: {e}"))?;
    Ok(xml_runs(&xml))
}

fn xml_runs(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let Some(gt) = rest[lt..].find('>') else {
            break;
        };
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        let name = tag.split([' ', '/']).next().unwrap_or("");
        match name {
            "w:t" if !tag.ends_with('/') => {
                let end = rest.find("</w:t>").unwrap_or(rest.len());
                out.push_str(&unescape(&rest[..end]));
                rest = &rest[end..];
            }
            "w:tab" => out.push('\t'),
            "w:br" | "w:cr" => out.push('\n'),
            _ if tag == "/w:p" => out.push('\n'),
            _ => {}
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_word_runs() {
        let xml = r#"<w:document><w:body><w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t xml:space="preserve"> &amp; welcome</w:t></w:r></w:p><w:p><w:r><w:t>Terms</w:t><w:tab/><w:t>30 days</w:t></w:r></w:p></w:body></w:document>"#;
        assert_eq!(xml_runs(xml), "Hello & welcome\nTerms\t30 days\n");

        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file(
                "word/document.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            z.write_all(xml.as_bytes()).unwrap();
            z.finish().unwrap();
        }
        let pages = extract(Path::new("a.docx"), "docx", buf.get_ref()).unwrap();
        assert!(pages[0].text.starts_with("Hello & welcome"));
        assert!(extract(Path::new("a.docx"), "docx", b"not a zip").is_err());
    }

    #[test]
    fn bad_pdf_is_an_error_not_a_panic() {
        assert!(extract(Path::new("a.pdf"), "pdf", b"%PDF-1.4 garbage").is_err());
    }

    #[test]
    fn spreadsheets_become_labelled_lines() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("prices.csv");
        std::fs::write(&p, "SKU,Name,Price\nBLT-M8,M8 bolt,1.20\n").unwrap();
        let pages = extract(&p, "csv", &std::fs::read(&p).unwrap()).unwrap();
        assert!(pages[0]
            .text
            .contains("SKU: BLT-M8, Name: M8 bolt, Price: 1.20"));
    }
}
