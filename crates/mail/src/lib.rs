//! Mail for the company's own server.
//!
//! * [`imap`] connects with TLS or STARTTLS and logs in with a password.
//! * [`sync`] pulls new inbox mail into the database, and [`watch`] keeps
//!   an IMAP IDLE connection open so new mail shows up within seconds.
//! * [`parse`] turns raw MIME into stored fields, and [`sanitize`] makes
//!   HTML safe to show.
//! * [`smtp`] checks that the SMTP login works. Sending arrives with the
//!   review queue in phase 3, behind an approved draft.
//!
//! Every message body is untrusted input. Nothing here follows links,
//! loads remote content or runs scripts from mail.

pub mod imap;
pub mod parse;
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

/// Reads an account's password from the keychain on a blocking thread.
pub async fn load_password(vault: Arc<dyn Vault>, account: &MailAccount) -> Result<SecretString> {
    let name = account.secret_name();
    let address = account.address.clone();
    tokio::task::spawn_blocking(move || vault.get(&name))
        .await
        .map_err(|e| Error::Vault(format!("keychain task failed: {e}")))??
        .ok_or_else(|| Error::Invalid(format!("no password saved for {address}")))
}

pub(crate) fn mail_err(e: impl std::fmt::Display) -> Error {
    Error::Mail(e.to_string())
}
