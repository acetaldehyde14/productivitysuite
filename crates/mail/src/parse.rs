//! Turns raw MIME into the fields the app stores.

use mail_parser::{MessageParser, MimeHeaders, PartType};
use ps_core::{Address, AttachmentInfo};

use crate::sanitize::sanitize_html;

/// Longest plain text body kept in the database. The raw file keeps the rest.
const MAX_TEXT: usize = 200_000;
const SNIPPET_LEN: usize = 180;

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    /// Unix milliseconds from the Date header.
    pub sent_at: Option<i64>,
    pub snippet: String,
    pub body_text: String,
    /// Sanitized, or none when the mail has no HTML part.
    pub body_html: Option<String>,
    pub blocked_remote: bool,
    pub attachments: Vec<AttachmentInfo>,
}

fn addresses<'a>(list: Option<&'a mail_parser::Address<'a>>) -> Vec<Address> {
    list.map(|a| {
        a.iter()
            .filter_map(|x| {
                Some(Address {
                    name: x.name().unwrap_or_default().trim().to_string(),
                    addr: x.address()?.trim().to_lowercase(),
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Cuts a string to at most `max` bytes on a char boundary.
fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// First lines of the body, skipping quoted replies, on one line.
pub fn snippet(text: &str) -> String {
    let joined = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('>'))
        .take_while(|l| !(l.starts_with("On ") && l.ends_with("wrote:")))
        .collect::<Vec<_>>()
        .join(" ");
    let collapsed = joined.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = collapsed.chars().take(SNIPPET_LEN).collect();
    if collapsed.chars().count() > SNIPPET_LEN {
        out.push('…');
    }
    out
}

/// Parses a raw message. Never fails: a message the parser cannot read
/// still gets stored with what could be read, so sync never stalls on it.
pub fn parse(raw: &[u8]) -> Parsed {
    let Some(msg) = MessageParser::default().parse(raw) else {
        let text = String::from_utf8_lossy(raw);
        let text = truncate(&text, MAX_TEXT).to_string();
        return Parsed {
            message_id: None,
            in_reply_to: None,
            from: Address {
                name: String::new(),
                addr: String::new(),
            },
            to: vec![],
            cc: vec![],
            subject: "(could not read this message)".into(),
            sent_at: None,
            snippet: snippet(&text),
            body_text: text,
            body_html: None,
            blocked_remote: false,
            attachments: vec![],
        };
    };

    let from = addresses(msg.from()).into_iter().next().unwrap_or(Address {
        name: String::new(),
        addr: String::new(),
    });

    // Only treat it as HTML mail when a real text/html part exists. The
    // parser would otherwise build HTML out of the plain text.
    let has_html = msg
        .html_bodies()
        .any(|p| matches!(p.body, PartType::Html(_)));
    let (body_html, blocked_remote) = if has_html {
        match msg.body_html(0) {
            Some(h) => {
                let clean = sanitize_html(truncate(&h, MAX_TEXT * 5));
                (Some(clean.html), clean.blocked_remote)
            }
            None => (None, false),
        }
    } else {
        (None, false)
    };

    let body_text = msg
        .body_text(0)
        .map(|t| truncate(&t, MAX_TEXT).replace("\r\n", "\n"))
        .unwrap_or_default();

    let attachments = msg
        .attachments()
        .map(|p| AttachmentInfo {
            name: p
                .attachment_name()
                .map(str::to_string)
                .unwrap_or_else(|| "attachment".into()),
            mime: p
                .content_type()
                .map(|c| match c.subtype() {
                    Some(sub) => format!("{}/{}", c.ctype(), sub),
                    None => c.ctype().to_string(),
                })
                .unwrap_or_else(|| "application/octet-stream".into()),
            size: p.len().min(u32::MAX as usize) as u32,
        })
        .collect();

    Parsed {
        message_id: msg.message_id().map(str::to_string),
        in_reply_to: msg.in_reply_to().as_text().map(str::to_string),
        from,
        to: addresses(msg.to()),
        cc: addresses(msg.cc()),
        subject: msg.subject().unwrap_or("(no subject)").trim().to_string(),
        sent_at: msg.date().map(|d| d.to_timestamp() * 1000),
        snippet: snippet(&body_text),
        body_text,
        body_html,
        blocked_remote,
        attachments,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = "From: \"Tan Mei Ling\" <MeiLing@Customer.sg>\r\n\
To: sales@example.com\r\n\
Cc: Boss <boss@customer.sg>, ops@customer.sg\r\n\
Subject: Quote for 200 pumps\r\n\
Date: Fri, 27 Nov 2026 09:30:00 +0800\r\n\
Message-ID: <abc@customer.sg>\r\n\
In-Reply-To: <prev@example.com>\r\n\
\r\n\
Hi,\r\n\
\r\n\
Please quote 200 units of the P-200 pump.\r\n\
\r\n\
On Thu, 26 Nov 2026 Sales wrote:\r\n\
> old text\r\n";

    #[test]
    fn reads_headers_and_plain_body() {
        let p = parse(PLAIN.as_bytes());
        assert_eq!(p.from.name, "Tan Mei Ling");
        assert_eq!(p.from.addr, "meiling@customer.sg");
        assert_eq!(p.to[0].addr, "sales@example.com");
        assert_eq!(p.cc.len(), 2);
        assert_eq!(p.subject, "Quote for 200 pumps");
        assert_eq!(p.message_id.as_deref(), Some("abc@customer.sg"));
        assert_eq!(p.in_reply_to.as_deref(), Some("prev@example.com"));
        // 2026-11-27 01:30 UTC
        assert_eq!(p.sent_at, Some(1_795_743_000_000));
        assert!(p.body_html.is_none());
        assert_eq!(p.snippet, "Hi, Please quote 200 units of the P-200 pump.");
        assert!(p.attachments.is_empty());
    }

    #[test]
    fn html_mail_is_sanitized_and_has_text() {
        let raw = "From: a@b.co\r\nSubject: Promo\r\nContent-Type: multipart/alternative; boundary=XX\r\n\r\n\
--XX\r\nContent-Type: text/plain\r\n\r\nPlain version\r\n\
--XX\r\nContent-Type: text/html\r\n\r\n<p>Hello<script>x()</script><img src=\"https://t.co/p.gif\"></p>\r\n\
--XX--\r\n";
        let p = parse(raw.as_bytes());
        let html = p.body_html.unwrap();
        assert!(html.contains("Hello"));
        assert!(!html.contains("script"));
        assert!(p.blocked_remote);
        assert!(p.body_text.contains("Plain version"));
    }

    #[test]
    fn lists_attachments() {
        let raw = "From: a@b.co\r\nSubject: PO\r\nContent-Type: multipart/mixed; boundary=XX\r\n\r\n\
--XX\r\nContent-Type: text/plain\r\n\r\nSee attached\r\n\
--XX\r\nContent-Type: application/pdf; name=\"po-1043.pdf\"\r\nContent-Disposition: attachment; filename=\"po-1043.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n\
--XX--\r\n";
        let p = parse(raw.as_bytes());
        assert_eq!(p.attachments.len(), 1);
        assert_eq!(p.attachments[0].name, "po-1043.pdf");
        assert_eq!(p.attachments[0].mime, "application/pdf");
        assert!(p.attachments[0].size > 0);
    }

    #[test]
    fn garbage_still_parses_to_something() {
        let p = parse(b"\xff\xfe not mail at all");
        assert!(!p.subject.is_empty());
    }

    #[test]
    fn snippet_is_short_and_skips_quotes() {
        let long = "word ".repeat(100);
        let s = snippet(&long);
        assert!(s.chars().count() <= SNIPPET_LEN + 1);
        assert!(s.ends_with('…'));
        assert_eq!(snippet("> quoted\nreal"), "real");
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        assert_eq!(truncate("héllo", 2), "h");
        assert_eq!(truncate("abc", 10), "abc");
    }
}
