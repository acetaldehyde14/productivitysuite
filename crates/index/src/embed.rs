//! Turns text into vectors for meaning based search.
//!
//! The [`Embedder`] trait is what search depends on. The built in
//! [`HashEmbedder`] needs no model download and runs in microseconds on a
//! laptop CPU: it hashes words and letter triples into a fixed size
//! vector, so "bolts" finds "bolt" and "stainles" finds "stainless". It
//! does not know synonyms. A neural model (such as bge-small through
//! fastembed) plugs in behind the same trait later; every vector records
//! its model name, and a model change reindexes the files.

pub trait Embedder: Send + Sync {
    /// Stored next to every vector.
    fn model(&self) -> &str;
    fn embed(&self, text: &str) -> Vec<f32>;
}

/// Feature hashing over words and character trigrams.
#[derive(Debug, Clone, Copy, Default)]
pub struct HashEmbedder;

pub const HASH_DIMS: usize = 2048;

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn add(v: &mut [f32], feature: &str, weight: f32) {
    let h = fnv1a(feature.as_bytes());
    let i = (h % v.len() as u64) as usize;
    let sign = if h >> 63 == 0 { 1.0 } else { -1.0 };
    v[i] += sign * weight;
}

/// Lower case words, with a plain English plural trimmed.
pub(crate) fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let w = w.to_lowercase();
            if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") {
                w[..w.len() - 1].to_string()
            } else {
                w
            }
        })
}

impl Embedder for HashEmbedder {
    fn model(&self) -> &str {
        "hash-ngram-v2"
    }

    fn embed(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0f32; HASH_DIMS];
        for w in words(text) {
            add(&mut v, &format!("w:{w}"), 1.0);
            let padded: Vec<char> = format!(" {w} ").chars().collect();
            for tri in padded.windows(3) {
                let t: String = tri.iter().collect();
                add(&mut v, &format!("t:{t}"), 0.4);
            }
        }
        normalize(&mut v);
        v
    }
}

pub fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        for x in v.iter_mut() {
            *x /= n;
        }
    }
}

/// Cosine similarity of two normalized vectors.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_text_scores_higher() {
        let e = HashEmbedder;
        let q = e.embed("stainless M8 bolts 40mm");
        let close = e.embed("Hex bolt M8 x 40mm, stainless steel");
        let far = e.embed("Delivery schedule for December");
        assert!(cosine(&q, &close) > cosine(&q, &far) + 0.2);
        assert!((cosine(&close, &close) - 1.0).abs() < 1e-5);
        assert_eq!(e.embed("").iter().filter(|x| **x != 0.0).count(), 0);
        // Unrelated words must not collide into a match.
        let bolt = e.embed("BLT-M10-50 Hex bolt M10 × 50mm Fasteners");
        assert!(cosine(&e.embed("acme"), &bolt) < 0.12);
    }

    #[test]
    fn plural_trim() {
        assert_eq!(
            words("Bolts glass Nuts").collect::<Vec<_>>(),
            vec!["bolt", "glass", "nut"]
        );
    }
}
