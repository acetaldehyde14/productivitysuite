//! Runs against a real IMAP and SMTP server. Skipped unless asked for:
//!
//! ```sh
//! PS_LIVE_HOST=mail.example.com PS_LIVE_USER=me@example.com PS_LIVE_PASS=... \
//! PS_LIVE_IMAPS=993 PS_LIVE_IMAP_STARTTLS=143 PS_LIVE_SMTPS=465 PS_LIVE_SMTP_STARTTLS=587 \
//!   cargo test -p ps-mail --test live_server -- --ignored --nocapture
//! ```
//!
//! It appends test messages to the inbox, so use a throwaway mailbox.
//!
//! [`live_pop3_and_smtp_login`] only logs in and lists, so it is safe on a
//! real mailbox. It reads its settings from `PS_LIVE_POP_*`:
//!
//! ```sh
//! PS_LIVE_POP_HOST=mail.example.com PS_LIVE_POP_PORT=995 PS_LIVE_POP_SECURITY=tls \
//! PS_LIVE_POP_USER=Me@Example.com PS_LIVE_POP_PASS=... \
//! PS_LIVE_SMTP_HOST=smtp.example.net PS_LIVE_SMTP_PORT=465 PS_LIVE_SMTP_SECURITY=tls \
//! PS_LIVE_SMTP_USER=relay@example.net PS_LIVE_SMTP_PASS=... \
//!   cargo test -p ps-mail --test live_server live_pop3 -- --ignored --nocapture
//! ```

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ps_core::{MailAccount, Protocol, Security};
use ps_mail::pop3::PopMailbox;
use ps_mail::{imap, pop3, smtp, sync, watch};
use ps_store::{Db, MailView, MessageQuery};
use ps_vault::{MemoryVault, SecretString, Vault};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn port(name: &str) -> u16 {
    env(name).parse().unwrap()
}

fn account(imap_port: u16, imap_sec: Security, smtp_port: u16, smtp_sec: Security) -> MailAccount {
    MailAccount {
        id: String::new(),
        address: env("PS_LIVE_USER"),
        display_name: "Live test".into(),
        username: env("PS_LIVE_USER"),
        incoming_protocol: Protocol::Imap,
        incoming_host: env("PS_LIVE_HOST"),
        incoming_port: imap_port,
        incoming_security: imap_sec,
        smtp_host: env("PS_LIVE_HOST"),
        smtp_port,
        smtp_security: smtp_sec,
        smtp_username: String::new(),
        accept_any_cert_name: false,
    }
}

async fn append(acc: &MailAccount, pw: &SecretString, subject: &str, html: bool) {
    let mut s = imap::connect(acc, pw).await.unwrap();
    let body = if html {
        format!(
            "From: Tan <tan@customer.sg>\r\nTo: {to}\r\nSubject: {subject}\r\nDate: {date}\r\n\
Content-Type: text/html; charset=utf-8\r\n\r\n<p>Please quote <b>200 pumps</b>.</p>\
<img src=\"https://tracker.example/p.gif\"><script>alert(1)</script>\r\n",
            to = acc.address,
            date = chrono::Utc::now().to_rfc2822()
        )
    } else {
        format!(
            "From: Lim <lim@supplier.sg>\r\nTo: {to}\r\nSubject: {subject}\r\nDate: {date}\r\n\r\nStock arrives Monday.\r\n",
            to = acc.address,
            date = chrono::Utc::now().to_rfc2822()
        )
    };
    s.append("INBOX", None, None, body.as_bytes())
        .await
        .unwrap();
    s.logout().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a real mail server, see the file header"]
async fn live_server_round_trip() {
    let pw = SecretString::from(env("PS_LIVE_PASS"));
    let tls = account(
        port("PS_LIVE_IMAPS"),
        Security::Tls,
        port("PS_LIVE_SMTPS"),
        Security::Tls,
    );
    let starttls = account(
        port("PS_LIVE_IMAP_STARTTLS"),
        Security::StartTls,
        port("PS_LIVE_SMTP_STARTTLS"),
        Security::StartTls,
    );

    // Logins over both kinds of TLS, and a clear error for a wrong password.
    imap::check(&tls, &pw).await.unwrap();
    imap::check(&starttls, &pw).await.unwrap();
    smtp::check(&tls, &pw).await.unwrap();
    smtp::check(&starttls, &pw).await.unwrap();
    let bad = SecretString::from("wrong");
    let e = imap::check(&tls, &bad).await.unwrap_err().to_string();
    assert!(e.contains("rejected the login"), "{e}");
    assert!(smtp::check(&starttls, &bad).await.is_err());
    println!("logins ok");

    append(&tls, &pw, "Quote request", true).await;
    append(&tls, &pw, "Stock update", false).await;

    let db = Db::open_in_memory().await.unwrap();
    let saved = db.save_account(&tls).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let r = sync::sync_account(&db, dir.path(), &saved, &pw)
        .await
        .unwrap();
    assert!(r.new_ids.len() >= 2, "{r:?}");
    let list = db
        .messages(&MessageQuery {
            view: MailView::Inbox,
            category: None,
            search: Some("pumps".into()),
            limit: 10,
            offset: 0,
        })
        .await
        .unwrap();
    let html = db.message(&list[0].id).await.unwrap();
    let body = html.body_html.unwrap();
    assert!(body.contains("200 pumps") && !body.contains("script") && !body.contains("tracker"));
    // Sync must not mark anything read on the server.
    assert!(!html.summary.seen);
    println!("synced {} messages", r.new_ids.len());

    // A second sync finds nothing new.
    assert!(sync::sync_account(&db, dir.path(), &saved, &pw)
        .await
        .unwrap()
        .new_ids
        .is_empty());

    // IDLE: the watcher calls back once on connect, then again on new mail.
    let vault: Arc<dyn Vault> = Arc::new(MemoryVault::default());
    vault.set(&saved.secret_name(), &pw).unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let (tx, rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(watch::watch_inbox(
        saved.clone(),
        vault,
        move || {
            h.fetch_add(1, Ordering::SeqCst);
        },
        rx,
    ));
    wait_for(&hits, 1, Duration::from_secs(15)).await;
    append(&tls, &pw, "Arrived during IDLE", false).await;
    wait_for(&hits, 2, Duration::from_secs(60)).await;
    println!("IDLE noticed new mail");
    let r = sync::sync_account(&db, dir.path(), &saved, &pw)
        .await
        .unwrap();
    assert_eq!(r.new_ids.len(), 1);

    tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
}

async fn wait_for(hits: &AtomicUsize, n: usize, max: Duration) {
    let start = std::time::Instant::now();
    while hits.load(Ordering::SeqCst) < n {
        assert!(start.elapsed() < max, "waited {max:?} for {n} callbacks");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Read only: logs in over POP3, lists the inbox, downloads the newest
/// message without deleting it, and checks the SMTP login. Sends nothing.
#[tokio::test]
#[ignore = "needs a real mail server, see the file header"]
async fn live_pop3_and_smtp_login() {
    let acc = MailAccount {
        id: String::new(),
        address: env("PS_LIVE_POP_USER"),
        display_name: "Live check".into(),
        username: env("PS_LIVE_POP_USER"),
        incoming_protocol: Protocol::Pop3,
        incoming_host: env("PS_LIVE_POP_HOST"),
        incoming_port: port("PS_LIVE_POP_PORT"),
        incoming_security: Security::parse(&env("PS_LIVE_POP_SECURITY")),
        smtp_host: env("PS_LIVE_SMTP_HOST"),
        smtp_port: port("PS_LIVE_SMTP_PORT"),
        smtp_security: Security::parse(&env("PS_LIVE_SMTP_SECURITY")),
        smtp_username: env("PS_LIVE_SMTP_USER"),
        accept_any_cert_name: false,
    }
    .normalized()
    .unwrap();
    let pw = SecretString::from(env("PS_LIVE_POP_PASS"));
    let smtp_pw = SecretString::from(env("PS_LIVE_SMTP_PASS"));

    let n = pop3::check(&acc, &pw).await.unwrap();
    println!("POP3 login works, {n} messages");
    let mut s = pop3::connect(&acc, &pw).await.unwrap();
    let list = s.list().await.unwrap();
    assert_eq!(list.len() as u32, n);
    if let Some((newest, _)) = list.last() {
        let body = s.retr(*newest).await.unwrap().unwrap();
        println!("newest message is {} bytes", body.len());
    }
    s.quit().await;

    smtp::check(&acc, &smtp_pw).await.unwrap();
    println!("SMTP login works, nothing sent");
}
