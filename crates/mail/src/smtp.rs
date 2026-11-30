//! SMTP. For now this only checks that the login works. Sending comes
//! with the review queue, and will only accept a draft the user approved.
//!
//! Some hosts run SMTP as a separate service with its own login, so the
//! name and password here may differ from the incoming mail ones. The
//! caller passes the SMTP password; [`crate::load_smtp_password`] picks
//! the right keychain entry.

use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::Tls;
use lettre::{AsyncSmtpTransport, Tokio1Executor};
use ps_core::{Error, MailAccount, Result, Security};
use ps_vault::{ExposeSecret, SecretString};

use crate::NETWORK_TIMEOUT;

fn transport(
    account: &MailAccount,
    password: &SecretString,
) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let host = account.smtp_host.as_str();
    let builder = match account.smtp_security {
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
        Ok(Err(e)) => Err(Error::Mail(format!("SMTP check for {host} failed: {e}"))),
        Err(_) => Err(Error::Mail(format!(
            "{host} did not answer in time. Port {} may be blocked on this network, try another.",
            account.smtp_port
        ))),
    }
}
