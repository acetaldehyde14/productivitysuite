//! Mail for the company's own server.
//!
//! * [`imap`] and [`pop3`] connect with TLS, STARTTLS or, if the user
//!   chose it, no encryption, and log in with a password.
//! * [`sync`] pulls new inbox mail into the database over either
//!   protocol. [`watch`] keeps an IMAP IDLE connection open so new mail
//!   shows up within seconds, or checks a POP3 inbox every few minutes.
//! * [`parse`] turns raw MIME into stored fields, and [`sanitize`] makes
//!   HTML safe to show.
//! * [`smtp`] checks that the SMTP login works. Sending arrives with the
//!   review queue in phase 3, behind an approved draft.
//!
//! Every message body is untrusted input. Nothing here follows links,
//! loads remote content or runs scripts from mail.

pub mod imap;
mod net;
pub mod parse;
pub mod pop3;
pub mod raw;
pub mod sanitize;
pub mod smtp;
pub mod sync;
mod tls;
pub mod watch;

use std::sync::Arc;
use std::time::Duration;

use ps_core::{Error, MailAccount, Result};
use ps_vault::{SecretString, Vault};

/// How long to wait for a server to answer before giving up.
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(30);

/// Reads an account's incoming mail password from the keychain on a
/// blocking thread.
pub async fn load_password(vault: Arc<dyn Vault>, account: &MailAccount) -> Result<SecretString> {
    let address = account.address.clone();
    load(vault, account.secret_name())
        .await?
        .ok_or_else(|| Error::Invalid(format!("no password saved for {address}")))
}

/// Reads the password SMTP logs in with: its own one when the account has
/// a separate SMTP login, otherwise the incoming mail password.
pub async fn load_smtp_password(
    vault: Arc<dyn Vault>,
    account: &MailAccount,
) -> Result<SecretString> {
    if !account.smtp_separate_login() {
        return load_password(vault, account).await;
    }
    let login = account.smtp_username.clone();
    load(vault, account.smtp_secret_name())
        .await?
        .ok_or_else(|| Error::Invalid(format!("no SMTP password saved for {login}")))
}

async fn load(vault: Arc<dyn Vault>, name: String) -> Result<Option<SecretString>> {
    tokio::task::spawn_blocking(move || vault.get(&name))
        .await
        .map_err(|e| Error::Vault(format!("keychain task failed: {e}")))?
}

pub(crate) fn mail_err(e: impl std::fmt::Display) -> Error {
    Error::Mail(e.to_string())
}
