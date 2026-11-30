//! Finds the logo in an uploaded PDF.
//!
//! Takes the largest picture in the file. JPEG pictures are used as they
//! are. Plain 8 bit RGB or grey pictures are turned into PNG, with their
//! transparency mask when there is one. Anything else is left out and the
//! user can add a logo by hand. Blocking, and never panics.

use lopdf::{Document, Object, Stream};

/// A picture ready to save: bytes and `image/png` or `image/jpeg`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

/// Biggest picture, in pixels, that is worth keeping as a logo.
const MAX_PIXELS: i64 = 4_000_000;

pub fn extract(pdf: &[u8]) -> Option<Picture> {
    std::panic::catch_unwind(|| extract_inner(pdf))
        .ok()
        .flatten()
}

fn int(doc: &Document, s: &Stream, key: &[u8]) -> Option<i64> {
    doc.dereference(s.dict.get(key).ok()?).ok()?.1.as_i64().ok()
}

fn extract_inner(pdf: &[u8]) -> Option<Picture> {
    let doc = Document::load_mem(pdf).ok()?;
    // Masks are images too, but only ever the transparency of another one.
    let masks: std::collections::HashSet<lopdf::ObjectId> = doc
        .objects
        .values()
        .filter_map(|o| {
            o.as_stream()
                .ok()?
                .dict
                .get(b"SMask")
                .ok()?
                .as_reference()
                .ok()
        })
        .collect();
    let mut images: Vec<(i64, &Stream)> = doc
        .objects
        .iter()
        .filter(|(id, _)| !masks.contains(id))
        .map(|(_, o)| o)
        .filter_map(|o| match o {
            Object::Stream(s)
                if s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image") =>
            {
                let area = int(&doc, s, b"Width")? * int(&doc, s, b"Height")?;
                (area > 0 && area <= MAX_PIXELS).then_some((area, s))
            }
            _ => None,
        })
        .collect();
    images.sort_by_key(|x| std::cmp::Reverse(x.0));
    images.into_iter().find_map(|(_, s)| picture(&doc, s))
}

fn picture(doc: &Document, s: &Stream) -> Option<Picture> {
    let filters = s.filters().unwrap_or_default();
    if filters == [b"DCTDecode".as_slice()] {
        return Some(Picture {
            bytes: s.content.clone(),
            mime: "image/jpeg",
        });
    }
    let w = int(doc, s, b"Width")? as u32;
    let h = int(doc, s, b"Height")? as u32;
    if int(doc, s, b"BitsPerComponent")? != 8 {
        return None;
    }
    let channels = channels(doc, s.dict.get(b"ColorSpace").ok()?)?;
    let pixels = if filters.is_empty() {
        s.content.clone()
    } else {
        s.decompressed_content().ok()?
    };
    let n = (w as usize) * (h as usize);
    if pixels.len() < n * channels {
        return None;
    }
    // The transparency mask, if it matches the picture.
    let alpha = s
        .dict
        .get(b"SMask")
        .ok()
        .and_then(|m| doc.dereference(m).ok())
        .and_then(|(_, m)| m.as_stream().ok())
        .filter(|m| {
            int(doc, m, b"Width") == Some(w as i64) && int(doc, m, b"Height") == Some(h as i64)
        })
        .and_then(|m| m.decompressed_content().ok())
        .filter(|a| a.len() >= n);

    // A mask with /Matte means the colours were pre-multiplied by the
    // alpha against that matte colour (black in practice). Undo it, or
    // soft edges come out dark.
    let premultiplied = s
        .dict
        .get(b"SMask")
        .ok()
        .and_then(|m| doc.dereference(m).ok())
        .and_then(|(_, m)| m.as_stream().ok())
        .is_some_and(|m| m.dict.has(b"Matte"));
    let mut pixels = pixels;
    if let (true, Some(a)) = (premultiplied, alpha.as_ref()) {
        for i in 0..n {
            let al = a[i] as u32;
            for c in 0..channels {
                let v = &mut pixels[i * channels + c];
                *v = (*v as u32 * 255 + al / 2)
                    .checked_div(al)
                    .unwrap_or(0)
                    .min(255) as u8;
            }
        }
    }
    if looks_blank(channels, &pixels[..n * channels], alpha.as_deref()) {
        return None;
    }
    let (color, data) = match (channels, alpha) {
        (3, Some(a)) => (
            png::ColorType::Rgba,
            (0..n)
                .flat_map(|i| [pixels[i * 3], pixels[i * 3 + 1], pixels[i * 3 + 2], a[i]])
                .collect(),
        ),
        (1, Some(a)) => (
            png::ColorType::GrayscaleAlpha,
            (0..n).flat_map(|i| [pixels[i], a[i]]).collect(),
        ),
        (3, None) => (png::ColorType::Rgb, pixels[..n * 3].to_vec()),
        (1, None) => (png::ColorType::Grayscale, pixels[..n].to_vec()),
        _ => return None,
    };
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(&data).ok()?;
    }
    Some(Picture {
        bytes: out,
        mime: "image/png",
    })
}

/// True for a background or shadow rather than a logo: almost nothing
/// visible, or every visible pixel close to one colour.
fn looks_blank(channels: usize, pixels: &[u8], alpha: Option<&[u8]>) -> bool {
    let n = pixels.len() / channels;
    let visible = |i: usize| alpha.is_none_or(|a| a[i] > 200);
    let shown: Vec<usize> = (0..n).filter(|&i| visible(i)).collect();
    if shown.len() * 100 < n {
        return true;
    }
    let first = &pixels[shown[0] * channels..shown[0] * channels + channels];
    let differs = shown.iter().filter(|&&i| {
        pixels[i * channels..i * channels + channels]
            .iter()
            .zip(first)
            .any(|(a, b)| a.abs_diff(*b) > 40)
    });
    // A logo has real colour or ink in at least 1% of what shows.
    differs.count() * 100 < shown.len()
}

/// 3 for RGB, 1 for grey. ICC based spaces say how many in `N`.
fn channels(doc: &Document, cs: &Object) -> Option<usize> {
    let (_, cs) = doc.dereference(cs).ok()?;
    match cs {
        Object::Name(n) if n == b"DeviceRGB" => Some(3),
        Object::Name(n) if n == b"DeviceGray" => Some(1),
        Object::Array(a) if a.first().and_then(|x| x.as_name().ok()) == Some(b"ICCBased") => {
            let (_, profile) = doc.dereference(a.get(1)?).ok()?;
            match profile
                .as_stream()
                .ok()?
                .dict
                .get(b"N")
                .ok()?
                .as_i64()
                .ok()?
            {
                3 => Some(3),
                1 => Some(1),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_backgrounds_are_not_logos() {
        // Plain pale yellow.
        assert!(looks_blank(3, &[255, 255, 204].repeat(100), None));
        // Nothing visible.
        assert!(looks_blank(1, &[0; 100], Some(&[0; 100])));
        // Navy letters on white.
        let mut px = [255u8, 255, 255].repeat(100);
        for i in 0..20 {
            px[i * 3..i * 3 + 3].copy_from_slice(&[13, 27, 62]);
        }
        assert!(!looks_blank(3, &px, None));
    }

    #[test]
    fn junk_gives_nothing() {
        assert_eq!(extract(b"not a pdf"), None);
        assert_eq!(extract(b""), None);
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn list_images() {
    let out = std::env::var("PS_OUT").ok();
    let pdf = std::fs::read(std::env::var("PS_SAMPLE_PDF").unwrap()).unwrap();
    let doc = Document::load_mem(&pdf).unwrap();
    for (id, o) in &doc.objects {
        if let Object::Stream(s) = o {
            let sub = s
                .dict
                .get(b"Subtype")
                .and_then(Object::as_name)
                .ok()
                .map(|n| String::from_utf8_lossy(n).to_string());
            if sub.as_deref() == Some("Image") || sub.as_deref() == Some("Form") {
                let mut d = s.dict.clone();
                d.remove(b"Length");
                if let (Some(dir), Some(p)) = (&out, picture(&doc, s)) {
                    std::fs::write(format!("{dir}/img-{}.png", id.0), &p.bytes).unwrap();
                }
                println!(
                    "{id:?} {:?} filters={:?} len={} dict={:?}",
                    sub,
                    s.filters()
                        .unwrap_or_default()
                        .iter()
                        .map(|f| String::from_utf8_lossy(f).to_string())
                        .collect::<Vec<_>>(),
                    s.content.len(),
                    d
                );
            }
        }
    }
}
