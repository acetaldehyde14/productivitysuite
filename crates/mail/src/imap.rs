//! IMAP connection and the [`Mailbox`] adapter that sync uses.
//!
//! Folders are opened with EXAMINE, which is read only, and bodies are
//! fetched with `BODY.PEEK[]`, so syncing never marks mail as read or
//! changes anything on the server.

use std::future::Future;

use async_imap::types::Flag;
use async_imap::{Client, Session};
use futures::TryStreamExt;
use ps_core::{Error, MailAccount, Result, Security};
use ps_store::Flags;
use ps_vault::{ExposeSecret, SecretString};

use crate::net::{connect_tcp, MailStream};
use crate::{mail_err, tls, NETWORK_TIMEOUT};

pub type ImapSession = Session<MailStream>;

/// What EXAMINE reports about a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectInfo {
    pub uidvalidity: u32,
    pub exists: u32,
    /// The UID the next new message will get, if the server says.
    pub uid_next: Option<u32>,
}

/// One fetched message.
#[derive(Debug, Clone)]
pub struct RawMail {
    pub uid: u32,
    pub flags: Flags,
    pub body: Vec<u8>,
}

/// The few IMAP operations sync needs. The real server implements it
/// through [`ImapMailbox`], and tests use an in memory fake.
pub trait Mailbox: Send {
    fn examine(&mut self, folder: &str) -> impl Future<Output = Result<SelectInfo>> + Send;
    /// Runs `UID SEARCH` and returns the UIDs in ascending order.
    fn search(&mut self, query: &str) -> impl Future<Output = Result<Vec<u32>>> + Send;
    fn fetch(&mut self, uids: &[u32]) -> impl Future<Output = Result<Vec<RawMail>>> + Send;
    fn flags(&mut self, uids: &[u32]) -> impl Future<Output = Result<Vec<(u32, Flags)>>> + Send;
}

/// Writes UIDs as an IMAP set, joining runs: `[1, 2, 3, 7]` becomes `1:3,7`.
pub fn uid_set(uids: &[u32]) -> String {
    let mut sorted = uids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut parts = Vec::new();
    let mut i = 0;
    while i < sorted.len() {
        let start = sorted[i];
        let mut end = start;
        while i + 1 < sorted.len() && sorted[i + 1] == end + 1 {
            i += 1;
            end = sorted[i];
        }
        parts.push(if start == end {
            start.to_string()
        } else {
            format!("{start}:{end}")
        });
        i += 1;
    }
    parts.join(",")
}

async fn timed<T, F>(what: &str, fut: F) -> Result<T>
where
    F: Future<Output = std::result::Result<T, async_imap::error::Error>>,
{
    match tokio::time::timeout(NETWORK_TIMEOUT, fut).await {
        Ok(r) => r.map_err(|e| Error::Mail(format!("{what}: {e}"))),
        Err(_) => Err(Error::Mail(format!(
            "{what}: the server did not answer in time"
        ))),
    }
}

/// Connects, sets up TLS when asked to, and logs in.
pub async fn connect(account: &MailAccount, password: &SecretString) -> Result<ImapSession> {
    let host = account.incoming_host.as_str();
    let tcp = connect_tcp(host, account.incoming_port).await?;

    let client = match account.incoming_security {
        Security::Tls => {
            let tls = tls::upgrade(tcp, host, account.accept_any_cert_name).await?;
            let mut client = Client::new(MailStream::Tls(Box::new(tls)));
            read_greeting(&mut client).await?;
            client
        }
        Security::StartTls => {
            let mut plain = Client::new(tcp);
            read_greeting(&mut plain).await?;
            timed("STARTTLS", plain.run_command_and_check_ok("STARTTLS", None)).await?;
            let tls = tls::upgrade(plain.into_inner(), host, account.accept_any_cert_name).await?;
            // No greeting follows STARTTLS.
            Client::new(MailStream::Tls(Box::new(tls)))
        }
        Security::None => {
            let mut client = Client::new(MailStream::Plain(tcp));
            read_greeting(&mut client).await?;
            client
        }
    };

    let login = client.login(&account.username, password.expose_secret());
    match tokio::time::timeout(NETWORK_TIMEOUT, login).await {
        Ok(Ok(session)) => Ok(session),
        Ok(Err((e, _))) => Err(Error::Mail(match e {
            async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => {
                format!("{host} rejected the login. Check the username and password.")
            }
            other => format!("login to {host} failed: {other}"),
        })),
        Err(_) => Err(Error::Mail(format!(
            "login to {host}: the server did not answer in time"
        ))),
    }
}

async fn read_greeting<T>(client: &mut Client<T>) -> Result<()>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    match tokio::time::timeout(NETWORK_TIMEOUT, client.read_response()).await {
        Ok(Ok(Some(_))) => Ok(()),
        Ok(Ok(None)) => Err(Error::Mail("the server closed the connection".into())),
        Ok(Err(e)) => Err(mail_err(e)),
        Err(_) => Err(Error::Mail("the server sent no greeting".into())),
    }
}

/// Logs in, opens the inbox and logs out. Used by "Test connection".
pub async fn check(account: &MailAccount, password: &SecretString) -> Result<u32> {
    let mut s = connect(account, password).await?;
    let mb = timed("open inbox", s.examine("INBOX")).await?;
    let _ = tokio::time::timeout(NETWORK_TIMEOUT, s.logout()).await;
    Ok(mb.exists)
}

fn flags_of<'a>(it: impl Iterator<Item = Flag<'a>>) -> Flags {
    let mut f = Flags::default();
    for flag in it {
        match flag {
            Flag::Seen => f.seen = true,
            Flag::Answered => f.answered = true,
            Flag::Flagged => f.flagged = true,
            _ => {}
        }
    }
    f
}

/// [`Mailbox`] over a live IMAP session.
pub struct ImapMailbox {
    pub session: ImapSession,
}

impl Mailbox for ImapMailbox {
    async fn examine(&mut self, folder: &str) -> Result<SelectInfo> {
        let mb = timed("open folder", self.session.examine(folder)).await?;
        let uidvalidity = mb
            .uid_validity
            .ok_or_else(|| Error::Mail("the server does not support UIDs".into()))?;
        Ok(SelectInfo {
            uidvalidity,
            exists: mb.exists,
            uid_next: mb.uid_next,
        })
    }

    async fn search(&mut self, query: &str) -> Result<Vec<u32>> {
        let set = timed("search", self.session.uid_search(query)).await?;
        let mut uids: Vec<u32> = set.into_iter().collect();
        uids.sort_unstable();
        Ok(uids)
    }

    async fn fetch(&mut self, uids: &[u32]) -> Result<Vec<RawMail>> {
        if uids.is_empty() {
            return Ok(vec![]);
        }
        let set = uid_set(uids);
        let fetches: Vec<_> = timed("fetch", async {
            self.session
                .uid_fetch(&set, "(UID FLAGS BODY.PEEK[])")
                .await?
                .try_collect()
                .await
        })
        .await?;
        Ok(fetches
            .iter()
            .filter_map(|f| {
                Some(RawMail {
                    uid: f.uid?,
                    flags: flags_of(f.flags()),
                    body: f.body()?.to_vec(),
                })
            })
            .collect())
    }

    async fn flags(&mut self, uids: &[u32]) -> Result<Vec<(u32, Flags)>> {
        if uids.is_empty() {
            return Ok(vec![]);
        }
        let set = uid_set(uids);
        let fetches: Vec<_> = timed("fetch flags", async {
            self.session
                .uid_fetch(&set, "(UID FLAGS)")
                .await?
                .try_collect()
                .await
        })
        .await?;
        Ok(fetches
            .iter()
            .filter_map(|f| Some((f.uid?, flags_of(f.flags()))))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uid_sets_join_runs() {
        assert_eq!(uid_set(&[]), "");
        assert_eq!(uid_set(&[5]), "5");
        assert_eq!(uid_set(&[3, 1, 2, 7, 9, 10]), "1:3,7,9:10");
        assert_eq!(uid_set(&[4, 4, 4]), "4");
    }
}
