use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{Error, Result};

/// How a connection to the mail server is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// TLS from the first byte. IMAP port 993, SMTP port 465.
    Tls,
    /// Plain connection upgraded with STARTTLS. IMAP 143, SMTP 587.
    StartTls,
}

impl Security {
    pub fn as_str(self) -> &'static str {
        match self {
            Security::Tls => "tls",
            Security::StartTls => "starttls",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "starttls" => Security::StartTls,
            _ => Security::Tls,
        }
    }
}

/// One mail account on the company's own server. The password is not
/// here. It lives in the keychain under [`MailAccount::secret_name`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MailAccount {
    /// UUID v7. Empty when the UI creates a new account.
    pub id: String,
    pub address: String,
    pub display_name: String,
    /// Login name. Often the same as the address.
    pub username: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_security: Security,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: Security,
}

impl MailAccount {
    /// Keychain entry that holds this account's password.
    pub fn secret_name(&self) -> String {
        format!("mail:{}", self.address.trim().to_lowercase())
    }

    /// Trims the text fields and checks the values before saving.
    pub fn normalized(&self) -> Result<Self> {
        let mut a = self.clone();
        a.address = a.address.trim().to_lowercase();
        a.display_name = a.display_name.trim().to_string();
        a.username = a.username.trim().to_string();
        a.imap_host = a.imap_host.trim().to_lowercase();
        a.smtp_host = a.smtp_host.trim().to_lowercase();
        if a.username.is_empty() {
            a.username = a.address.clone();
        }

        let parts: Vec<&str> = a.address.split('@').collect();
        if parts.len() != 2 || parts[0].is_empty() || !parts[1].contains('.') {
            return Err(Error::Invalid("enter a full email address".into()));
        }
        if a.address.chars().any(|c| c.is_whitespace() || c == '/') {
            return Err(Error::Invalid(
                "the email address has a space or slash in it".into(),
            ));
        }
        for (label, host) in [("IMAP", &a.imap_host), ("SMTP", &a.smtp_host)] {
            let ok = !host.is_empty()
                && host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
            if !ok {
                return Err(Error::Invalid(format!("enter a valid {label} server name")));
            }
        }
        if a.imap_port == 0 || a.smtp_port == 0 {
            return Err(Error::Invalid("ports must be between 1 and 65535".into()));
        }
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn sample() -> MailAccount {
        MailAccount {
            id: String::new(),
            address: " Sales@Example.com ".into(),
            display_name: "Sales".into(),
            username: String::new(),
            imap_host: "Mail.Example.com".into(),
            imap_port: 993,
            imap_security: Security::Tls,
            smtp_host: "mail.example.com".into(),
            smtp_port: 587,
            smtp_security: Security::StartTls,
        }
    }

    #[test]
    fn normalizes_and_defaults_username() {
        let a = sample().normalized().unwrap();
        assert_eq!(a.address, "sales@example.com");
        assert_eq!(a.username, "sales@example.com");
        assert_eq!(a.imap_host, "mail.example.com");
        assert_eq!(a.secret_name(), "mail:sales@example.com");
    }

    #[test]
    fn rejects_bad_values() {
        let mut a = sample();
        a.address = "sales".into();
        assert!(a.normalized().is_err());

        let mut a = sample();
        a.imap_host = "mail example.com".into();
        assert!(a.normalized().is_err());

        let mut a = sample();
        a.smtp_port = 0;
        assert!(a.normalized().is_err());
    }

    #[test]
    fn security_round_trips() {
        for s in [Security::Tls, Security::StartTls] {
            assert_eq!(Security::parse(s.as_str()), s);
        }
    }
}

/// A name and address from a From, To or Cc header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    pub name: String,
    pub addr: String,
}

/// What the reader shows about an attachment. Opening attachments comes in
/// a later phase, through an indexed id and never a raw path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentInfo {
    pub name: String,
    pub mime: String,
    pub size: u32,
}

/// What the AI thinks a message is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    QuoteRequest,
    Order,
    Invoice,
    Support,
    Supplier,
    Newsletter,
    Personal,
    Other,
}

impl Category {
    pub const ALL: [Category; 8] = [
        Category::QuoteRequest,
        Category::Order,
        Category::Invoice,
        Category::Support,
        Category::Supplier,
        Category::Newsletter,
        Category::Personal,
        Category::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Category::QuoteRequest => "quote_request",
            Category::Order => "order",
            Category::Invoice => "invoice",
            Category::Support => "support",
            Category::Supplier => "supplier",
            Category::Newsletter => "newsletter",
            Category::Personal => "personal",
            Category::Other => "other",
        }
    }

    /// Reads a stored or model written value. Anything unknown is `Other`.
    pub fn parse(s: &str) -> Self {
        let s = s.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        Category::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .unwrap_or(Category::Other)
    }
}

#[cfg(test)]
mod category_tests {
    use super::*;

    #[test]
    fn parses_loose_model_output() {
        assert_eq!(Category::parse("Quote request"), Category::QuoteRequest);
        assert_eq!(Category::parse("quote-request"), Category::QuoteRequest);
        assert_eq!(Category::parse("INVOICE"), Category::Invoice);
        assert_eq!(Category::parse("spam?"), Category::Other);
        for c in Category::ALL {
            assert_eq!(Category::parse(c.as_str()), c);
        }
    }
}
