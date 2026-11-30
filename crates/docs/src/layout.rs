use std::sync::OnceLock;

use ps_core::docs::{date_parts, format_money};
use ps_core::{DocData, DocKind, Error, Result};
use serde_json::{json, Value};
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime};
use typst::layout::PagedDocument;
use typst::syntax::{FileId, Source, VirtualPath};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, World};
use typst_kit::fonts::{FontSearcher, FontSlot};

const TEMPLATE: &str = include_str!("quote.typ");

/// Fonts are looked up once: the system ones (Times New Roman and Arial on
/// Windows) and Typst's own as a fallback.
struct Fonts {
    book: LazyHash<FontBook>,
    slots: Vec<FontSlot>,
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let found = FontSearcher::new()
            .include_system_fonts(true)
            .include_embedded_fonts(true)
            .search();
        tracing::debug!(fonts = found.fonts.len(), "fonts found");
        Fonts {
            book: LazyHash::new(found.book),
            slots: found.fonts,
        }
    })
}

fn library() -> &'static LazyHash<Library> {
    static LIB: OnceLock<LazyHash<Library>> = OnceLock::new();
    LIB.get_or_init(|| LazyHash::new(Library::default()))
}

/// Everything one compile can see: the template, the data and the logo.
/// There is no file system and no network.
struct DocWorld {
    main: Source,
    data: Bytes,
    logo: Option<(FileId, Bytes)>,
}

fn file_id(name: &str) -> FileId {
    FileId::new(None, VirtualPath::new(name))
}

impl World for DocWorld {
    fn library(&self) -> &LazyHash<Library> {
        library()
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &fonts().book
    }
    fn main(&self) -> FileId {
        self.main.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else {
            Err(FileError::NotFound(id.vpath().as_rootless_path().into()))
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == file_id("data.json") {
            return Ok(self.data.clone());
        }
        match &self.logo {
            Some((logo_id, bytes)) if *logo_id == id => Ok(bytes.clone()),
            _ => Err(FileError::NotFound(id.vpath().as_rootless_path().into())),
        }
    }
    fn font(&self, index: usize) -> Option<Font> {
        fonts().slots.get(index)?.get()
    }
    fn today(&self, _offset: Option<i64>) -> Option<Datetime> {
        None
    }
}

/// What to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Pdf,
    /// One SVG per page.
    Svg,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Rendered {
    Pdf(Vec<u8>),
    Svg(Vec<String>),
}

/// The values the template shows. Every amount is computed and formatted
/// here, in Rust.
fn view(doc: &DocData, logo_name: Option<&str>) -> Result<Value> {
    let totals = doc.totals()?;
    let cur = doc.currency.as_str();
    let (day, suffix, rest) = date_parts(&doc.date);
    let no_label = match doc.kind {
        DocKind::Quote => "Quote No.",
        DocKind::Invoice => "Invoice No.",
    };
    // Number first, then the currency after the first detail, as on the
    // company's own form: No., Payment, Currency, Validity, Lead-time.
    let mut details = vec![json!({ "label": no_label, "value": doc.number })];
    let mut info = doc.info.iter();
    if let Some(first) = info.next() {
        details.push(json!({ "label": first.label, "value": first.value }));
    }
    details.push(json!({ "label": "Currency", "value": doc.currency }));
    details.extend(info.map(|r| json!({ "label": r.label, "value": r.value })));

    let rows: Vec<Value> = doc
        .lines
        .iter()
        .zip(&totals.line_totals)
        .map(|(l, ext)| {
            json!({
                "part_no": l.part_no,
                "description": l.description,
                "qty": l.qty.to_string(),
                "uom": l.uom,
                "unit": format_money(l.unit_price, cur),
                "ext": format_money(*ext, cur),
            })
        })
        .collect();

    // One line and no GST needs no totals block, as on the original form.
    let mut total_rows = vec![];
    if doc.lines.len() > 1 || doc.gst_rate_bp.is_some() {
        total_rows.push(json!({ "label": "Subtotal", "value": format_money(totals.subtotal, cur), "strong": false }));
        if let Some(bp) = doc.gst_rate_bp {
            let pct = if bp % 100 == 0 {
                format!("{}", bp / 100)
            } else {
                format!("{}.{:02}", bp / 100, bp % 100)
                    .trim_end_matches('0')
                    .to_string()
            };
            total_rows.push(json!({ "label": format!("GST {pct}%"), "value": format_money(totals.gst, cur), "strong": false }));
        }
        total_rows.push(json!({ "label": format!("Total ({cur})"), "value": format_money(totals.total, cur), "strong": true }));
    }

    Ok(json!({
        "title": doc.title(),
        "serif": ["Times New Roman", "Liberation Serif", "Tinos", "Libertinus Serif"],
        "sans": ["Arial", "Liberation Sans", "Arimo", "Helvetica", "DejaVu Sans", "Libertinus Serif"],
        "company": { "name": doc.company.name, "lines": doc.company.lines },
        "logo": logo_name,
        "date": { "day": day, "suffix": suffix, "rest": rest },
        "customer": { "name": doc.customer.name, "lines": doc.customer.lines },
        "attn": doc.attn,
        "details": details,
        "intro": doc.intro,
        "headers": [
            ["PRODUCT", "PARTNUMBER"],
            ["DESCRIPTION"],
            ["UNIT"],
            ["UOM"],
            ["UNIT PRICE", format!("({cur})")],
            ["EXTENDED PRICE", format!("({cur})")],
        ],
        "rows": rows,
        "totals": total_rows,
        "notes": doc.notes,
        "footer": doc.footer,
    }))
}

/// Lays out `doc`. `logo` is PNG or JPEG bytes with its MIME type.
/// Blocking: run it on a blocking thread.
pub fn render(doc: &DocData, logo: Option<(&[u8], &str)>, output: Output) -> Result<Rendered> {
    let doc = doc.validated()?;
    let logo = logo.map(|(bytes, mime)| {
        let name = if mime == "image/jpeg" {
            "logo.jpg"
        } else {
            "logo.png"
        };
        (name, Bytes::new(bytes.to_vec()))
    });
    let data = serde_json::to_vec(&view(&doc, logo.as_ref().map(|(n, _)| *n))?)?;
    let world = DocWorld {
        main: Source::new(file_id("main.typ"), TEMPLATE.to_string()),
        data: Bytes::new(data),
        logo: logo.map(|(name, b)| (file_id(name), b)),
    };
    let fail = |what: &str, diags: &[typst::diag::SourceDiagnostic]| {
        let msg = diags
            .iter()
            .map(|d| d.message.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        Error::Invalid(format!("could not {what} the document: {msg}"))
    };
    let paged = typst::compile::<PagedDocument>(&world)
        .output
        .map_err(|d| fail("lay out", &d))?;
    let out = match output {
        Output::Pdf => Rendered::Pdf(
            typst_pdf::pdf(&paged, &typst_pdf::PdfOptions::default())
                .map_err(|d| fail("save", &d))?,
        ),
        Output::Svg => Rendered::Svg(paged.pages.iter().map(typst_svg::svg).collect()),
    };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ps_core::{DocLine, InfoRow, Party};

    fn doc() -> DocData {
        DocData {
            kind: DocKind::Quote,
            company: Party {
                name: "Example Trading Pte Ltd".into(),
                lines: vec![
                    "10 Sample Crescent #03-27".into(),
                    "Singapore 100002".into(),
                ],
            },
            date: "2026-03-05".into(),
            customer: Party {
                name: "Acme Semiconductor Pte. Ltd.".into(),
                lines: vec!["1 Example Road".into()],
            },
            attn: "Ms Lim Mei Hua".into(),
            number: "260100001".into(),
            currency: "EUR".into(),
            info: vec![InfoRow {
                label: "Payment".into(),
                value: "30 days NET".into(),
            }],
            intro: "We are pleased to quote the following.".into(),
            lines: vec![DocLine {
                part_no: "10001".into(),
                // Typst markup in the data stays plain text.
                description: "WIDGET #panic(\"x\") *bold* $x$ [link]".into(),
                qty: 2,
                uom: "EA".into(),
                unit_price: 195_103,
            }],
            gst_rate_bp: Some(900),
            notes: "Line one\nLine two".into(),
            footer: "Submitted by Alex Tan".into(),
        }
    }

    #[test]
    fn view_has_rust_computed_amounts() {
        let v = view(&doc(), None).unwrap();
        assert_eq!(v["rows"][0]["ext"], "€ 3,902.06");
        assert_eq!(v["totals"][1]["label"], "GST 9%");
        assert_eq!(v["totals"][1]["value"], "€ 351.19");
        assert_eq!(v["totals"][2]["value"], "€ 4,253.25");
        let labels: Vec<_> = v["details"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["label"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(labels, ["Quote No.", "Payment", "Currency"]);
    }

    #[test]
    fn renders_pdf_and_svg_with_data_as_text() {
        // A 1x1 PNG.
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99,
            0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let Rendered::Pdf(pdf) = render(&doc(), Some((png, "image/png")), Output::Pdf).unwrap()
        else {
            panic!("wanted a PDF")
        };
        assert!(pdf.starts_with(b"%PDF"));
        let Rendered::Svg(pages) = render(&doc(), None, Output::Svg).unwrap() else {
            panic!("wanted SVG")
        };
        assert_eq!(pages.len(), 1);
        assert!(pages[0].starts_with("<svg"));
    }

    #[test]
    fn bad_data_is_refused_before_layout() {
        let mut d = doc();
        d.currency = "x".into();
        assert!(render(&d, None, Output::Svg).is_err());
    }
}

/// Renders a sample and pulls the logo out of a real PDF, for a person to
/// look at. `PS_SAMPLE_PDF=<file> PS_OUT=<dir> cargo test -p ps-docs
/// look_at_sample -- --ignored`
#[cfg(test)]
#[test]
#[ignore]
fn look_at_sample() {
    let src = std::fs::read(std::env::var("PS_SAMPLE_PDF").unwrap()).unwrap();
    let out = std::path::PathBuf::from(std::env::var("PS_OUT").unwrap());
    let logo = crate::logo::extract(&src);
    println!("logo: {:?}", logo.as_ref().map(|p| (p.mime, p.bytes.len())));
    if let Some(p) = &logo {
        std::fs::write(
            out.join(if p.mime == "image/png" {
                "logo.png"
            } else {
                "logo.jpg"
            }),
            &p.bytes,
        )
        .unwrap();
    }
    let mut d = ps_core::DocData {
        kind: DocKind::Quote,
        company: ps_core::Party {
            name: "Example Trading Pte Ltd".into(),
            lines: vec![
                "10 Sample Crescent #03-26".into(),
                "Sample TechPark".into(),
                "Singapore 100002".into(),
                "Co. Reg./GST Reg. 200000000X".into(),
            ],
        },
        date: "2026-03-05".into(),
        customer: ps_core::Party {
            name: "Acme Semiconductor Pte. Ltd.".into(),
            lines: vec!["1 Example Road".into(), "Singapore 100001".into()],
        },
        attn: "Ms Lim Mei Hua".into(),
        number: "260100001".into(),
        currency: "EUR".into(),
        info: vec![
            ps_core::InfoRow {
                label: "Payment".into(),
                value: "30 days NET".into(),
            },
            ps_core::InfoRow {
                label: "Validity".into(),
                value: "End Dec 2026".into(),
            },
            ps_core::InfoRow {
                label: "Lead-time".into(),
                value: "13 ~ 18 Weeks ARO".into(),
            },
        ],
        intro: "We are pleased to quote the following.".into(),
        lines: vec![ps_core::DocLine {
            part_no: "10001".into(),
            description: "WIDGET, 1/2\" STROKE, LONG +5mm, v2".into(),
            qty: 1,
            uom: "EA".into(),
            unit_price: 195_103,
        }],
        gst_rate_bp: None,
        notes: String::new(),
        footer: "Submitted by Alex Tan".into(),
    };
    let l = logo.as_ref().map(|p| (p.bytes.as_slice(), p.mime));
    let Rendered::Pdf(pdf) = render(&d, l, Output::Pdf).unwrap() else {
        panic!()
    };
    std::fs::write(out.join("sample.pdf"), pdf).unwrap();
    d.lines.push(ps_core::DocLine {
        part_no: "10002".into(),
        description: "SECOND LINE".into(),
        qty: 3,
        uom: "EA".into(),
        unit_price: 120_000,
    });
    d.gst_rate_bp = Some(900);
    let Rendered::Pdf(pdf) = render(&d, l, Output::Pdf).unwrap() else {
        panic!()
    };
    std::fs::write(out.join("sample-gst.pdf"), pdf).unwrap();
}
