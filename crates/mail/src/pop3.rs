//! POP3, for hosts that offer no IMAP.
//!
//! The app only reads: it lists messages with UIDL and downloads them with
//! RETR. It never sends DELE, so mail stays on the server and other
//! devices still see it. POP3 has no folders, flags or push, so sync
//! covers the inbox and the watcher checks it on a timer.

use std::future::Future;

use ps_core::{Error, MailAccount, Result, Security};
use ps_vault::{ExposeSecret, SecretString};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufStream,
};

use crate::net::{connect_tcp, MailStream};
use crate::{tls, NETWORK_TIMEOUT};

/// Longest single line accepted from the server. RFC 5322 allows 998
/// characters; this leaves room for servers that ignore that.
const MAX_LINE: u64 = 64 * 1024;
/// Largest message the app downloads. Bigger ones are skipped.
pub const MAX_MESSAGE: usize = 50 * 1024 * 1024;

/// The two POP3 operations sync needs. [`PopSession`] implements it for
/// a real server and tests use an in memory fake.
pub trait PopMailbox: Send {
    /// Message numbers and their UIDLs, in the server's order, oldest first.
    fn list(&mut self) -> impl Future<Output = Result<Vec<(u32, String)>>> + Send;
    /// Downloads one message. `Ok(None)` means it is over [`MAX_MESSAGE`].
    fn retr(&mut self, number: u32) -> impl Future<Output = Result<Option<Vec<u8>>>> + Send;
}

/// A logged in POP3 connection.
pub struct PopSession {
    io: BufStream<MailStream>,
    host: String,
}

async fn timed<T>(host: &str, what: &str, fut: impl Future<Output = Result<T>>) -> Result<T> {
    match tokio::time::timeout(NETWORK_TIMEOUT, fut).await {
        Ok(r) => r,
        Err(_) => Err(Error::Mail(format!("{host}: no answer to {what} in time"))),
    }
}

/// Reads one line, without its line ending.
async fn read_line<R: AsyncBufRead + Unpin>(r: &mut R) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    let n = (&mut *r)
        .take(MAX_LINE)
        .read_until(b'\n', &mut buf)
        .await
        .map_err(|e| Error::Mail(format!("POP3 read failed: {e}")))?;
    if n == 0 {
        return Err(Error::Mail("the server closed the connection".into()));
    }
    if buf.last() != Some(&b'\n') {
        return Err(Error::Mail(
            "the server sent a line that is too long".into(),
        ));
    }
    buf.pop();
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(buf)
}

/// Reads a status line. `+OK` gives the rest of the line, `-ERR` an error.
async fn read_status<R: AsyncBufRead + Unpin>(r: &mut R) -> std::result::Result<String, String> {
    let line = read_line(r).await.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&line).into_owned();
    if let Some(rest) = text.strip_prefix("+OK") {
        Ok(rest.trim().to_string())
    } else if let Some(rest) = text.strip_prefix("-ERR") {
        Err(rest.trim().to_string())
    } else {
        Err(format!(
            "unexpected reply: {}",
            text.chars().take(80).collect::<String>()
        ))
    }
}

/// Reads a multi line body up to the lone `.` line, undoing dot stuffing.
/// Lines end in CRLF in the result. Returns `None`, after reading to the
/// end, when the body is larger than `limit`.
async fn read_multiline<R: AsyncBufRead + Unpin>(
    r: &mut R,
    limit: usize,
) -> Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    let mut too_big = false;
    loop {
        let line = read_line(r).await?;
        if line == b"." {
            break;
        }
        let line = line.strip_prefix(b".").unwrap_or(&line);
        if too_big || out.len() + line.len() + 2 > limit {
            too_big = true;
            out.clear();
            continue;
        }
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    Ok(if too_big { None } else { Some(out) })
}

async fn send<W: AsyncWrite + Unpin>(w: &mut W, line: &str) -> Result<()> {
    if line.contains(['\r', '\n']) {
        return Err(Error::Invalid(
            "a login name or password has a line break in it".into(),
        ));
    }
    w.write_all(line.as_bytes())
        .await
        .and(w.write_all(b"\r\n").await)
        .and(w.flush().await)
        .map_err(|e| Error::Mail(format!("POP3 write failed: {e}")))
}

/// Parses the lines of a UIDL listing: `<number> <uidl>`.
fn parse_uidl(body: &[u8]) -> Vec<(u32, String)> {
    String::from_utf8_lossy(body)
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            let n = parts.next()?.parse().ok()?;
            let id = parts.next()?;
            Some((n, id.to_string()))
        })
        .collect()
}

/// Connects, sets up TLS when asked to, and logs in with USER and PASS.
pub async fn connect(account: &MailAccount, password: &SecretString) -> Result<PopSession> {
    let host = account.incoming_host.clone();
    let tcp = connect_tcp(&host, account.incoming_port).await?;

    let stream = match account.incoming_security {
        Security::Tls => MailStream::Tls(Box::new(
            tls::upgrade(tcp, &host, account.accept_any_cert_name).await?,
        )),
        Security::None => MailStream::Plain(tcp),
        Security::StartTls => {
            let mut plain = tokio::io::BufReader::new(tcp);
            timed(&host, "the greeting", async {
                read_status(&mut plain).await.map(drop).map_err(Error::Mail)
            })
            .await?;
            send(&mut plain, "STLS").await?;
            timed(&host, "STLS", async {
                read_status(&mut plain).await.map(drop).map_err(|e| {
                    Error::Mail(format!(
                        "{host} does not offer STLS ({e}). Pick TLS or another port."
                    ))
                })
            })
            .await?;
            // Anything already buffered arrived before encryption. Refuse
            // it rather than trust it.
            if !plain.buffer().is_empty() {
                return Err(Error::Mail(format!("{host} sent data before TLS started")));
            }
            let tls = tls::upgrade(plain.into_inner(), &host, account.accept_any_cert_name).await?;
            return login(
                PopSession {
                    io: BufStream::new(MailStream::Tls(Box::new(tls))),
                    host,
                },
                account,
                password,
            )
            .await;
        }
    };
    let mut s = PopSession {
        io: BufStream::new(stream),
        host,
    };
    let h = s.host.clone();
    timed(&h, "the greeting", async {
        read_status(&mut s.io).await.map(drop).map_err(Error::Mail)
    })
    .await?;
    login(s, account, password).await
}

async fn login(
    mut s: PopSession,
    account: &MailAccount,
    password: &SecretString,
) -> Result<PopSession> {
    let host = s.host.clone();
    let user = account.username.clone();
    timed(&host, "the login", async {
        send(&mut s.io, &format!("USER {user}")).await?;
        let rejected = |_| {
            Error::Mail(format!(
                "{host} rejected the login for {user}. Check the login name, which may need to match the case of the address, and the password."
            ))
        };
        read_status(&mut s.io).await.map_err(rejected)?;
        send(&mut s.io, &format!("PASS {}", password.expose_secret())).await?;
        read_status(&mut s.io).await.map_err(rejected)?;
        Ok(())
    })
    .await?;
    Ok(s)
}

impl PopSession {
    /// Messages in the mailbox, from STAT.
    pub async fn count(&mut self) -> Result<u32> {
        let host = self.host.clone();
        timed(&host, "STAT", async {
            send(&mut self.io, "STAT").await?;
            let ok = read_status(&mut self.io)
                .await
                .map_err(|e| Error::Mail(format!("STAT failed: {e}")))?;
            ok.split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| Error::Mail("the server sent a bad STAT reply".into()))
        })
        .await
    }

    /// Ends the session. The server deletes nothing, as no DELE was sent.
    pub async fn quit(mut self) {
        let _ = tokio::time::timeout(NETWORK_TIMEOUT, async {
            if send(&mut self.io, "QUIT").await.is_ok() {
                let _ = read_status(&mut self.io).await;
            }
        })
        .await;
    }
}

impl PopMailbox for PopSession {
    async fn list(&mut self) -> Result<Vec<(u32, String)>> {
        let host = self.host.clone();
        timed(&host, "UIDL", async {
            send(&mut self.io, "UIDL").await?;
            read_status(&mut self.io).await.map_err(|e| {
                Error::Mail(format!(
                    "{host} does not support UIDL ({e}), which the app needs to tell new mail apart"
                ))
            })?;
            let body = read_multiline(&mut self.io, MAX_MESSAGE)
                .await?
                .ok_or_else(|| Error::Mail("the UIDL list is too long".into()))?;
            Ok(parse_uidl(&body))
        })
        .await
    }

    async fn retr(&mut self, number: u32) -> Result<Option<Vec<u8>>> {
        let host = self.host.clone();
        // Large messages over a slow link need longer than one command.
        let fut = async {
            send(&mut self.io, &format!("RETR {number}")).await?;
            read_status(&mut self.io)
                .await
                .map_err(|e| Error::Mail(format!("RETR {number} failed: {e}")))?;
            read_multiline(&mut self.io, MAX_MESSAGE).await
        };
        match tokio::time::timeout(NETWORK_TIMEOUT * 10, fut).await {
            Ok(r) => r,
            Err(_) => Err(Error::Mail(format!(
                "{host}: download of message {number} timed out"
            ))),
        }
    }
}

/// Logs in, counts the inbox and logs out. Used by "Test connection".
pub async fn check(account: &MailAccount, password: &SecretString) -> Result<u32> {
    let mut s = connect(account, password).await?;
    let n = s.count().await;
    s.quit().await;
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn status_lines() {
        let mut r = BufReader::new(&b"+OK ready\r\n-ERR nope\r\n* what\r\n"[..]);
        assert_eq!(read_status(&mut r).await, Ok("ready".into()));
        assert_eq!(read_status(&mut r).await, Err("nope".into()));
        assert!(read_status(&mut r).await.is_err());
        // End of stream is an error, not a hang.
        assert!(read_status(&mut r).await.is_err());
    }

    #[tokio::test]
    async fn multiline_undoes_dot_stuffing() {
        let raw = b"Subject: hi\r\n\r\n..leading dot\r\n.\r\n+OK next\r\n";
        let mut r = BufReader::new(&raw[..]);
        let body = read_multiline(&mut r, 1000).await.unwrap().unwrap();
        assert_eq!(body, b"Subject: hi\r\n\r\n.leading dot\r\n");
        // The reader stops at the end marker.
        assert_eq!(read_status(&mut r).await, Ok("next".into()));
    }

    #[tokio::test]
    async fn multiline_skips_oversized_but_reads_to_the_end() {
        let raw = b"aaaaaaaaaa\r\nbbbbbbbbbb\r\n.\r\n+OK after\r\n";
        let mut r = BufReader::new(&raw[..]);
        assert_eq!(read_multiline(&mut r, 15).await.unwrap(), None);
        assert_eq!(read_status(&mut r).await, Ok("after".into()));
    }

    #[tokio::test]
    async fn bare_lf_lines_are_accepted() {
        let mut r = BufReader::new(&b"+OK\nline\n.\n"[..]);
        assert_eq!(read_status(&mut r).await, Ok(String::new()));
        assert_eq!(
            read_multiline(&mut r, 100).await.unwrap().unwrap(),
            b"line\r\n"
        );
    }

    #[test]
    fn uidl_listing() {
        let v = parse_uidl(b"1 abc\r\n2 def-1\r\nbad\r\n3\r\n");
        assert_eq!(v, vec![(1, "abc".into()), (2, "def-1".into())]);
    }

    #[tokio::test]
    async fn refuses_line_breaks_in_commands() {
        let mut sink = Vec::new();
        assert!(send(&mut sink, "PASS a\r\nDELE 1").await.is_err());
        assert!(sink.is_empty());
    }

    /// Runs the client against a scripted server on localhost, without TLS.
    #[tokio::test]
    async fn talks_to_a_plain_server() {
        use tokio::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let mut io = BufStream::new(sock);
            let mut seen = Vec::new();
            io.write_all(b"+OK POP3 ready\r\n").await.unwrap();
            io.flush().await.unwrap();
            loop {
                let line = String::from_utf8(read_line(&mut io).await.unwrap()).unwrap();
                seen.push(line.clone());
                let reply: &[u8] = match line.split(' ').next().unwrap() {
                    "USER" => b"+OK\r\n",
                    "PASS" if line == "PASS s3cret" => b"+OK logged in\r\n",
                    "PASS" => b"-ERR bad password\r\n",
                    "STAT" => b"+OK 2 300\r\n",
                    "UIDL" => b"+OK\r\n1 aaa\r\n2 bbb\r\n.\r\n",
                    "RETR" => b"+OK\r\nSubject: two\r\n\r\n..dot\r\n.\r\n",
                    "QUIT" => {
                        io.write_all(b"+OK bye\r\n").await.unwrap();
                        io.flush().await.unwrap();
                        break;
                    }
                    _ => b"-ERR unknown\r\n",
                };
                io.write_all(reply).await.unwrap();
                io.flush().await.unwrap();
            }
            seen
        });

        let account = MailAccount {
            id: String::new(),
            address: "MaximusChow@Example.sg".into(),
            display_name: String::new(),
            username: "MaximusChow@Example.sg".into(),
            incoming_protocol: ps_core::Protocol::Pop3,
            incoming_host: "127.0.0.1".into(),
            incoming_port: port,
            incoming_security: Security::None,
            smtp_host: "127.0.0.1".into(),
            smtp_port: 25,
            smtp_security: Security::None,
            smtp_username: String::new(),
            accept_any_cert_name: false,
        };
        let mut s = connect(&account, &SecretString::from("s3cret".to_string()))
            .await
            .unwrap();
        assert_eq!(s.count().await.unwrap(), 2);
        assert_eq!(
            s.list().await.unwrap(),
            vec![(1, "aaa".into()), (2, "bbb".into())]
        );
        assert_eq!(
            s.retr(2).await.unwrap().unwrap(),
            b"Subject: two\r\n\r\n.dot\r\n"
        );
        s.quit().await;
        let seen = server.await.unwrap();
        // The login name keeps its case, and nothing is ever deleted.
        assert_eq!(seen[0], "USER MaximusChow@Example.sg");
        assert!(seen.iter().all(|l| !l.starts_with("DELE")));
    }
}
