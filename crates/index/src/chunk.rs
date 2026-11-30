//! Splits text into overlapping chunks of about [`TARGET`] characters,
//! breaking at paragraphs, then lines, then spaces.

use crate::extract::Page;

/// About 400 to 500 tokens of English.
pub const TARGET: usize = 1800;
pub const OVERLAP: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub page: Option<u32>,
    pub text: String,
}

fn clean(s: &str) -> String {
    // Collapse runs of spaces and blank lines that PDF extraction leaves.
    let mut out = String::with_capacity(s.len());
    let mut blank = 0;
    for line in s.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(&line);
    }
    out
}

/// Byte index at or before `max` where a cut looks natural.
fn cut_at(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    let window = &s[..end];
    let floor = end / 2;
    for sep in ["\n\n", "\n", ". ", " "] {
        if let Some(i) = window.rfind(sep) {
            if i >= floor {
                return i + sep.len();
            }
        }
    }
    end
}

pub fn chunk_text(text: &str, page: Option<u32>) -> Vec<Chunk> {
    let text = clean(text);
    let mut out = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let rest = &text[start..];
        let end = cut_at(rest, TARGET);
        let piece = rest[..end].trim();
        if !piece.is_empty() {
            out.push(Chunk {
                page,
                text: piece.to_string(),
            });
        }
        if end >= rest.len() {
            break;
        }
        // Step back for overlap, to a word start.
        let mut next = end.saturating_sub(OVERLAP);
        while next > 0 && !rest.is_char_boundary(next) {
            next -= 1;
        }
        if let Some(sp) = rest[next..end].find(' ') {
            next += sp + 1;
        }
        if next == 0 {
            next = end;
        }
        start += next;
    }
    out
}

pub fn chunk_pages(pages: &[Page]) -> Vec<Chunk> {
    pages
        .iter()
        .flat_map(|p| chunk_text(&p.text, p.page))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_one_chunk() {
        let c = chunk_text("  Hello   world \n\n\n Next ", Some(2));
        assert_eq!(
            c,
            vec![Chunk {
                page: Some(2),
                text: "Hello world\n\nNext".into()
            }]
        );
        assert!(chunk_text("   \n ", None).is_empty());
    }

    #[test]
    fn long_text_overlaps_and_covers_everything() {
        let para: String = (0..60)
            .map(|i| format!("Sentence number {i} about bolts. "))
            .collect();
        let text = format!("{para}\n\n{para}\n\nÜnïcödé ending {}", "é".repeat(500));
        let chunks = chunk_text(&text, None);
        assert!(chunks.len() >= 3);
        assert!(chunks.iter().all(|c| c.text.len() <= TARGET));
        assert!(chunks.last().unwrap().text.ends_with('é'));
        // Neighbours share some words.
        let tail: String = chunks[0]
            .text
            .chars()
            .rev()
            .take(40)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let tail_word = tail.split_whitespace().nth(1).unwrap();
        assert!(chunks[1].text.contains(tail_word));
    }
}
