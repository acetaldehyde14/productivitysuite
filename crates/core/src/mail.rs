use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{Error, Result};

/// How a connection to the mail server is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// TLS from the first byte. IMAP 993, POP3 995, SMTP 465.
    Tls,
    /// Plain connection upgraded with STARTTLS (STLS for POP3).
    /// IMAP 143, POP3 110, SMTP 587.
    StartTls,
    /// No encryption at all. The password crosses the network in the
    /// clear. Only for servers that offer nothing better.
    None,
}

impl Security {
    pub fn as_str(self) -> &'static str {
        match self {
            Security::Tls => "tls",
            Security::StartTls => "starttls",
            Security::None => "none",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "starttls" => Security::StartTls,
            "none" => Security::None,
            _ => Security::Tls,
        }
    }
}

/// How the app reads incoming mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// Folders, flags and push (IDLE). The better choice when offered.
    Imap,
    /// Inbox only, no flags, checked on a timer. Mail stays on the server.
    Pop3,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Imap => "imap",
            Protocol::Pop3 => "pop3",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "pop3" => Protocol::Pop3,
            _ => Protocol::Imap,
        }
    }

    /// The usual port for a protocol and security choice.
    pub fn default_port(self, security: Security) -> u16 {
        match (self, security) {
            (Protocol::Imap, Security::Tls) => 993,
            (Protocol::Imap, _) => 143,
            (Protocol::Pop3, Security::Tls) => 995,
            (Protocol::Pop3, _) => 110,
        }
    }
}

/// One mail account on the company's own server. Passwords are not
/// here. They live in the keychain under [`MailAccount::secret_name`] and,
/// when SMTP has its own login, [`MailAccount::smtp_secret_name`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MailAccount {
    /// UUID v7. Empty when the UI creates a new account.
    pub id: String,
    pub address: String,
    pub display_name: String,
    /// Login name for incoming mail. Often the address itself. Kept as
    /// typed, because some servers treat it as case sensitive.
    pub username: String,
    pub incoming_protocol: Protocol,
    pub incoming_host: String,
    pub incoming_port: u16,
    pub incoming_security: Security,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: Security,
    /// SMTP login name when the outgoing server has its own login and
    /// password. Empty means SMTP uses the incoming login and password.
    pub smtp_username: String,
    /// Accept a certificate made out to a different server name, as long
    /// as it is otherwise valid: issued by a trusted authority and not
    /// expired. Shared hosts often serve the customer's domain with a
    /// certificate for their own server. Off by default.
    pub accept_any_cert_name: bool,
}

impl MailAccount {
    /// Keychain entry that holds the incoming mail password.
    pub fn secret_name(&self) -> String {
        format!("mail:{}", self.address.trim().to_lowercase())
    }

    /// Keychain entry for the separate SMTP password.
    pub fn smtp_secret_name(&self) -> String {
        format!("smtp:{}", self.address.trim().to_lowercase())
    }

    /// True when SMTP logs in with its own name and password.
    pub fn smtp_separate_login(&self) -> bool {
        !self.smtp_username.trim().is_empty()
    }

    /// The name SMTP logs in with.
    pub fn smtp_login(&self) -> &str {
        if self.smtp_separate_login() {
            &self.smtp_username
        } else {
            &self.username
        }
    }

    /// Trims the text fields and checks the values before saving.
    pub fn normalized(&self) -> Result<Self> {
        let mut a = self.clone();
        a.username = a.username.trim().to_string();
        if a.username.is_empty() {
            a.username = a.address.trim().to_string();
        }
        // Kept as typed. Keychain names lowercase it on their own.
        a.address = a.address.trim().to_string();
        a.display_name = a.display_name.trim().to_string();
        a.incoming_host = a.incoming_host.trim().to_lowercase();
        a.smtp_host = a.smtp_host.trim().to_lowercase();
        a.smtp_username = a.smtp_username.trim().to_string();

        let parts: Vec<&str> = a.address.split('@').collect();
        if parts.len() != 2 || parts[0].is_empty() || !parts[1].contains('.') {
            return Err(Error::Invalid("enter a full email address".into()));
        }
        if a.address.chars().any(|c| c.is_whitespace() || c == '/') {
            return Err(Error::Invalid(
                "the email address has a space or slash in it".into(),
            ));
        }
        for (label, host) in [("incoming", &a.incoming_host), ("SMTP", &a.smtp_host)] {
            let ok = !host.is_empty()
                && host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
            if !ok {
                return Err(Error::Invalid(format!("enter a valid {label} server name")));
            }
        }
        if a.incoming_port == 0 || a.smtp_port == 0 {
            return Err(Error::Invalid("ports must be between 1 and 65535".into()));
        }
        for name in [&a.username, &a.smtp_username] {
            if name.chars().any(|c| c.is_control() || c == ' ') {
                return Err(Error::Invalid("a login name has a space in it".into()));
            }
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
            incoming_protocol: Protocol::Imap,
            incoming_host: "Mail.Example.com".into(),
            incoming_port: 993,
            incoming_security: Security::Tls,
            smtp_host: "mail.example.com".into(),
            smtp_port: 587,
            smtp_security: Security::StartTls,
            smtp_username: String::new(),
            accept_any_cert_name: false,
        }
    }

    #[test]
    fn normalizes_and_defaults_username() {
        let a = sample().normalized().unwrap();
        // Kept as typed: some servers check the case.
        assert_eq!(a.address, "Sales@Example.com");
        assert_eq!(a.username, "Sales@Example.com");
        assert_eq!(a.incoming_host, "mail.example.com");
        assert_eq!(a.secret_name(), "mail:sales@example.com");
        assert_eq!(a.smtp_secret_name(), "smtp:sales@example.com");
        assert!(!a.smtp_separate_login());
        assert_eq!(a.smtp_login(), "Sales@Example.com");
    }

    #[test]
    fn separate_smtp_login() {
        let mut a = sample();
        a.smtp_username = " relay@host.example.net ".into();
        let a = a.normalized().unwrap();
        assert!(a.smtp_separate_login());
        assert_eq!(a.smtp_login(), "relay@host.example.net");
        assert_eq!(a.username, "Sales@Example.com");
    }

    #[test]
    fn rejects_bad_values() {
        let mut a = sample();
        a.address = "sales".into();
        assert!(a.normalized().is_err());

        let mut a = sample();
        a.incoming_host = "mail example.com".into();
        assert!(a.normalized().is_err());

        let mut a = sample();
        a.smtp_port = 0;
        assert!(a.normalized().is_err());

        let mut a = sample();
        a.smtp_username = "two words".into();
        assert!(a.normalized().is_err());
    }

    #[test]
    fn enums_round_trip() {
        for s in [Security::Tls, Security::StartTls, Security::None] {
            assert_eq!(Security::parse(s.as_str()), s);
        }
        for p in [Protocol::Imap, Protocol::Pop3] {
            assert_eq!(Protocol::parse(p.as_str()), p);
        }
        assert_eq!(Protocol::Pop3.default_port(Security::Tls), 995);
        assert_eq!(Protocol::Pop3.default_port(Security::None), 110);
        assert_eq!(Protocol::Imap.default_port(Security::StartTls), 143);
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
    /// Promotions, ads, sales offers and cold outreach.
    Marketing,
    Personal,
    Other,
}

impl Category {
    pub const ALL: [Category; 9] = [
        Category::QuoteRequest,
        Category::Order,
        Category::Invoice,
        Category::Support,
        Category::Supplier,
        Category::Newsletter,
        Category::Marketing,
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
            Category::Marketing => "marketing",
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
