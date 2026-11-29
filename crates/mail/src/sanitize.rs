//! Makes mail HTML safe to show.
//!
//! The reader shows mail in a sandboxed frame with scripts off and a strict
//! content policy. This is the first layer: it removes scripts, forms,
//! frames, event handlers and anything that loads from the network, so a
//! tracking pixel or a remote stylesheet never fires.

use std::borrow::Cow;
use std::collections::HashSet;

/// Sanitized HTML plus what was taken out, so the UI can say so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanHtml {
    pub html: String,
    /// True when remote images were removed.
    pub blocked_remote: bool,
}

/// Values in a `style` attribute that could load something or run code.
fn unsafe_css(value: &str) -> bool {
    let v = value
        .to_ascii_lowercase()
        .replace(['\\', ' ', '\t', '\n', '\r'], "");
    [
        "url(",
        "expression(",
        "javascript:",
        "behavior:",
        "@import",
        "-moz-binding",
    ]
    .iter()
    .any(|bad| v.contains(bad))
}

pub fn sanitize_html(input: &str) -> CleanHtml {
    let blocked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = blocked.clone();
    let tags: HashSet<&str> = [
        "a",
        "abbr",
        "b",
        "blockquote",
        "br",
        "caption",
        "center",
        "code",
        "col",
        "colgroup",
        "dd",
        "del",
        "div",
        "dl",
        "dt",
        "em",
        "font",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "hr",
        "i",
        "img",
        "ins",
        "li",
        "ol",
        "p",
        "pre",
        "q",
        "s",
        "small",
        "span",
        "strike",
        "strong",
        "sub",
        "sup",
        "table",
        "tbody",
        "td",
        "tfoot",
        "th",
        "thead",
        "tr",
        "tt",
        "u",
        "ul",
    ]
    .into_iter()
    .collect();
    let generic: HashSet<&str> = [
        "align",
        "bgcolor",
        "border",
        "cellpadding",
        "cellspacing",
        "color",
        "colspan",
        "dir",
        "face",
        "height",
        "rowspan",
        "size",
        "style",
        "title",
        "valign",
        "width",
    ]
    .into_iter()
    .collect();

    let html = ammonia::Builder::default()
        .tags(tags)
        .generic_attributes(generic)
        .add_tag_attributes("a", ["href"])
        .add_tag_attributes("img", ["src", "alt"])
        // Only inline images. cid: parts are not served yet, and remote
        // images would tell the sender when and where the mail was opened.
        .url_schemes(["http", "https", "mailto", "data"].into_iter().collect())
        .link_rel(Some("noopener noreferrer nofollow"))
        .set_tag_attribute_value("a", "target", "_blank")
        .attribute_filter(move |tag, attr, value| match (tag, attr) {
            (_, "style") if unsafe_css(value) => None,
            ("img", "src") => {
                let v = value.trim_start().to_ascii_lowercase();
                if v.starts_with("data:image/") && !v.starts_with("data:image/svg") {
                    Some(Cow::Borrowed(value))
                } else {
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                    None
                }
            }
            ("a", "href") if value.trim_start().to_ascii_lowercase().starts_with("data:") => None,
            _ => Some(Cow::Borrowed(value)),
        })
        .clean(input)
        .to_string();

    CleanHtml {
        html,
        blocked_remote: blocked.load(std::sync::atomic::Ordering::Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(s: &str) -> String {
        sanitize_html(s).html
    }

    #[test]
    fn removes_scripts_and_handlers() {
        let out = clean(
            r#"<p onclick="steal()">Hi<script>alert(1)</script></p><img src=x onerror=alert(1)>"#,
        );
        assert!(!out.contains("script"));
        assert!(!out.contains("onclick"));
        assert!(!out.contains("onerror"));
        assert!(out.contains("Hi"));
    }

    #[test]
    fn removes_forms_frames_and_styles_blocks() {
        let out = clean(
            r#"<form action="https://evil"><input name=p></form><iframe src="https://evil"></iframe>
               <style>body{background:url(https://evil/t.gif)}</style><object data=x></object>ok"#,
        );
        for bad in ["form", "input", "iframe", "style>", "evil", "object"] {
            assert!(!out.contains(bad), "{bad} survived: {out}");
        }
        assert!(out.contains("ok"));
    }

    #[test]
    fn blocks_remote_images_and_keeps_inline_ones() {
        let r = sanitize_html(
            r#"<img src="https://track.example/p.gif"><img src="data:image/png;base64,AAAA">"#,
        );
        assert!(r.blocked_remote);
        assert!(!r.html.contains("track.example"));
        assert!(r.html.contains("data:image/png;base64,AAAA"));

        let r = sanitize_html(r#"<img src="data:image/svg+xml;base64,PHN2Zz4=">"#);
        assert!(!r.html.contains("svg"));

        let r = sanitize_html("<p>no images</p>");
        assert!(!r.blocked_remote);
    }

    #[test]
    fn drops_css_that_loads_or_runs() {
        let out = clean(
            r#"<div style="background: URL(https://evil/x)">a</div><span style="color: red">b</span>"#,
        );
        assert!(!out.to_lowercase().contains("url("));
        assert!(out.contains(r#"style="color: red""#));
        let out = clean(r#"<div style="width: expression(alert(1))">c</div>"#);
        assert!(!out.contains("expression"));
        let out = clean(r#"<div style="background:u\rl(https://evil/x)">c</div>"#);
        assert!(!out.contains("evil"));
    }

    #[test]
    fn links_are_inert() {
        let out = clean(
            r#"<a href="javascript:alert(1)">x</a><a href="https://ok.example">y</a><a href="data:text/html,hi">z</a>"#,
        );
        assert!(!out.contains("javascript"));
        assert!(!out.contains("data:text"));
        assert!(out.contains(r#"href="https://ok.example""#));
        assert!(out.contains("noopener"));
        assert!(out.contains(r#"target="_blank""#));
    }
}
