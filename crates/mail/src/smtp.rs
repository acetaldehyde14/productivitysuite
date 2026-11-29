//! SMTP. Phase 1 only checks that the login works. Sending comes with the
//! review queue, and will only accept a draft the user approved.

use lettre::transport::smtp::authentication::Credentials;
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
    }
    .map_err(|e| Error::Mail(format!("SMTP setup for {host} failed: {e}")))?;
    Ok(builder
        .port(account.smtp_port)
        .timeout(Some(NETWORK_TIMEOUT))
        .credentials(Credentials::new(
            account.username.clone(),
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
            "{host} rejected the SMTP login. Check the username and password."
        ))),
        Ok(Err(e)) => Err(Error::Mail(format!("SMTP check for {host} failed: {e}"))),
        Err(_) => Err(Error::Mail(format!("{host} did not answer in time"))),
    }
}
