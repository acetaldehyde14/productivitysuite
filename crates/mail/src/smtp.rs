//! SMTP: checks that the login works, and sends a reply the user
//! approved. [`send`] is only called from the app's send command, which
//! first claims an approved draft whose content still matches the hash
//! taken at approval. The AI has no way to reach it.
//!
//! Some hosts run SMTP as a separate service with its own login, so the
//! name and password here may differ from the incoming mail ones. The
//! caller passes the SMTP password; [`crate::load_smtp_password`] picks
//! the right keychain entry.

use lettre::message::header::ContentType;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{CertificateStore, Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use ps_core::{Address, Error, MailAccount, Result, Security};
use ps_vault::{ExposeSecret, SecretString};

use crate::NETWORK_TIMEOUT;

fn transport(
    account: &MailAccount,
    password: &SecretString,
) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let host = account.smtp_host.as_str();
    let any_name = account.accept_any_cert_name;
    let builder = match account.smtp_security {
        Security::Tls if any_name => any_name_tls(host).map(|p| {
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host).tls(Tls::Wrapper(p))
        }),
        Security::StartTls if any_name => any_name_tls(host).map(|p| {
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host).tls(Tls::Required(p))
        }),
        Security::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host),
        Security::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host),
        // The user chose a server without encryption. Never upgrade on
        // our own here: a host whose certificate does not match would
        // then fail in a way the user cannot fix from Settings.
        Security::None => {
            Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host).tls(Tls::None))
        }
    }
    .map_err(|e| Error::Mail(format!("SMTP setup for {host} failed: {e}")))?;
    Ok(builder
        .port(account.smtp_port)
        .timeout(Some(NETWORK_TIMEOUT))
        // Plain password login. No SPA or NTLM.
        .authentication(vec![Mechanism::Plain, Mechanism::Login])
        .credentials(Credentials::new(
            account.smtp_login().to_string(),
            password.expose_secret().to_string(),
        ))
        .build())
}

/// TLS that accepts a certificate made out to another server name. The
/// chain and dates are still checked, against Mozilla's root list:
/// lettre skips only the name check with that list, not with the
/// operating system's verifier.
fn any_name_tls(host: &str) -> std::result::Result<TlsParameters, lettre::transport::smtp::Error> {
    TlsParameters::builder(host.to_string())
        .certificate_store(CertificateStore::WebpkiRoots)
        .dangerous_accept_invalid_hostnames(true)
        .build_rustls()
}

/// Connects, logs in and says goodbye. Sends nothing.
pub async fn check(account: &MailAccount, password: &SecretString) -> Result<()> {
    let host = account.smtp_host.clone();
    let t = transport(account, password)?;
    match tokio::time::timeout(NETWORK_TIMEOUT * 2, t.test_connection()).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err(Error::Mail(format!(
            "{host} accepted the connection but did not respond"
        ))),
        Ok(Err(e)) if e.is_permanent() => Err(Error::Mail(format!(
            "{host} rejected the SMTP login for {}. Check the SMTP login name and password.",
            account.smtp_login()
        ))),
        Ok(Err(e)) if e.is_tls() => Err(Error::Mail(crate::tls::tls_failure(
            &host,
            &format!("{e:?}"),
        ))),
        Ok(Err(e)) => Err(Error::Mail(format!("SMTP check for {host} failed: {e}"))),
        Err(_) => Err(Error::Mail(format!(
            "{host} did not answer in time. Port {} may be blocked on this network, try another.",
            account.smtp_port
        ))),
    }
}

/// A plain text reply, ready to go.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub body: String,
    /// The Message-ID of the mail being answered, so it threads.
    pub in_reply_to: Option<String>,
    /// That message's own In-Reply-To, kept in References.
    pub references: Option<String>,
}

fn mailbox(a: &Address) -> Result<Mailbox> {
    let addr = a
        .addr
        .trim()
        .parse()
        .map_err(|_| Error::Invalid(format!("{} is not an email address", a.addr)))?;
    let name = a.name.trim();
    Ok(Mailbox::new(
        (!name.is_empty()).then(|| name.to_string()),
        addr,
    ))
}

/// Builds the MIME message. Kept apart from [`send`] so it can be tested
/// without a server.
pub fn build(account: &MailAccount, mail: &Outgoing) -> Result<lettre::Message> {
    if mail.to.is_empty() {
        return Err(Error::Invalid("the reply has no recipient".into()));
    }
    let from = mailbox(&Address {
        name: account.display_name.clone(),
        addr: account.address.clone(),
    })?;
    let mut b = lettre::Message::builder()
        .from(from)
        .subject(mail.subject.replace(['\r', '\n'], " "));
    for a in &mail.to {
        b = b.to(mailbox(a)?);
    }
    for a in &mail.cc {
        b = b.cc(mailbox(a)?);
    }
    let clean_id = |s: &str| s.trim().replace(['\r', '\n'], "");
    if let Some(id) = mail
        .in_reply_to
        .as_deref()
        .map(clean_id)
        .filter(|s| !s.is_empty())
    {
        let refs = match mail
            .references
            .as_deref()
            .map(clean_id)
            .filter(|s| !s.is_empty())
        {
            Some(r) => format!("{r} {id}"),
            None => id.clone(),
        };
        b = b.in_reply_to(id).references(refs);
    }
    b.header(ContentType::TEXT_PLAIN)
        .body(mail.body.replace("\r\n", "\n").replace('\n', "\r\n"))
        .map_err(|e| Error::Mail(format!("could not build the message: {e}")))
}

/// Sends one approved reply. The caller has already checked approval.
pub async fn send(account: &MailAccount, password: &SecretString, mail: &Outgoing) -> Result<()> {
    let message = build(account, mail)?;
    let host = account.smtp_host.clone();
    let t = transport(account, password)?;
    match tokio::time::timeout(NETWORK_TIMEOUT * 2, t.send(message)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) if e.is_permanent() => {
            Err(Error::Mail(format!("{host} refused the message: {e}")))
        }
        Ok(Err(e)) if e.is_tls() => Err(Error::Mail(crate::tls::tls_failure(
            &host,
            &format!("{e:?}"),
        ))),
        Ok(Err(e)) => Err(Error::Mail(format!("sending through {host} failed: {e}"))),
        Err(_) => Err(Error::Mail(format!(
            "{host} did not answer in time. The reply may not have gone out."
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> MailAccount {
        MailAccount {
            id: String::new(),
            address: "sales@example.com".into(),
            display_name: "Max".into(),
            username: String::new(),
            incoming_protocol: ps_core::Protocol::Pop3,
            incoming_host: "mail.example.com".into(),
            incoming_port: 995,
            incoming_security: Security::Tls,
            smtp_host: "smtp.example.net".into(),
            smtp_port: 465,
            smtp_security: Security::Tls,
            smtp_username: String::new(),
            accept_any_cert_name: false,
        }
    }

    fn outgoing() -> Outgoing {
        Outgoing {
            to: vec![Address {
                name: "Tan Ah Kow".into(),
                addr: "tan@customer.sg".into(),
            }],
            cc: vec![],
            subject: "Re: Quote\r\nBcc: evil@x.com".into(),
            body: "Hi Tan,\nS$145.00 each.\n".into(),
            in_reply_to: Some("<abc@customer.sg>".into()),
            references: Some("<root@customer.sg>".into()),
        }
    }

    #[test]
    fn builds_a_threaded_plain_reply() {
        let acc = account();
        let raw = String::from_utf8(build(&acc, &outgoing()).unwrap().formatted()).unwrap();
        assert!(
            raw.contains("To: \"Tan Ah Kow\" <tan@customer.sg>"),
            "{raw}"
        );
        assert!(raw.contains("In-Reply-To: <abc@customer.sg>"));
        assert!(raw.contains("References: <root@customer.sg> <abc@customer.sg>"));
        assert!(raw.contains("Content-Type: text/plain"));
        // A line break in the subject cannot add a header.
        assert!(!raw.contains("\r\nBcc:"));
        assert!(raw.contains(&acc.address));
    }

    #[test]
    fn refuses_bad_recipients() {
        let acc = account();
        let mut m = outgoing();
        m.to[0].addr = "nope".into();
        assert!(build(&acc, &m).is_err());
        m.to.clear();
        assert!(build(&acc, &m).is_err());
    }
}
