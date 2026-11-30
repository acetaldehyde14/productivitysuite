//! Makes mail HTML safe to show.
//!
//! The reader shows mail in a sandboxed frame with scripts off and a strict
//! content policy. This is the first layer: it removes scripts, forms,
//! frames, event handlers and anything that loads from the network, so a
//! tracking pixel or a remote stylesheet never fires. The one exception is
//! remote pictures, which the user can choose to load. Scripts are never
//! kept, whatever the settings say.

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

/// `remote_images` keeps `http` and `https` picture sources. Everything
/// else that loads from the network is removed either way.
pub fn sanitize_html(input: &str, remote_images: bool) -> CleanHtml {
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
        // Inline images, and remote ones only when the user allows them:
        // they tell the sender when and where the mail was opened. cid:
        // parts are not served yet.
        .url_schemes(["http", "https", "mailto", "data"].into_iter().collect())
        .link_rel(Some("noopener noreferrer nofollow"))
        .set_tag_attribute_value("a", "target", "_blank")
        .attribute_filter(move |tag, attr, value| match (tag, attr) {
            (_, "style") if unsafe_css(value) => None,
            ("img", "src") => {
                let v = value.trim_start().to_ascii_lowercase();
                let inline = v.starts_with("data:image/") && !v.starts_with("data:image/svg");
                let remote = v.starts_with("https://") || v.starts_with("http://");
                if inline || (remote_images && remote) {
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
        sanitize_html(s, false).html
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
            false,
        );
        assert!(r.blocked_remote);
        assert!(!r.html.contains("track.example"));
        assert!(r.html.contains("data:image/png;base64,AAAA"));

        let r = sanitize_html(r#"<img src="data:image/svg+xml;base64,PHN2Zz4=">"#, false);
        assert!(!r.html.contains("svg"));

        let r = sanitize_html("<p>no images</p>", false);
        assert!(!r.blocked_remote);
    }

    #[test]
    fn remote_images_load_when_allowed_but_nothing_else_does() {
        let input = r#"<img src="https://cdn.example/logo.png"><img src="javascript:alert(1)">
            <img src="ftp://x/y.png"><script>alert(1)</script>
            <div style="background:url(https://track.example/x)">a</div>
            <iframe src="https://evil"></iframe><a href="https://ok.example">y</a>"#;
        let r = sanitize_html(input, true);
        assert!(r.html.contains(r#"src="https://cdn.example/logo.png""#));
        for bad in ["javascript", "ftp:", "script", "track.example", "iframe"] {
            assert!(!r.html.contains(bad), "{bad} survived: {}", r.html);
        }
        assert!(r.html.contains("https://ok.example"));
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
