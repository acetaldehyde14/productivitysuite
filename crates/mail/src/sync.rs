//! Pulls new inbox mail into the database.
//!
//! The first sync takes the last [`FIRST_SYNC_DAYS`] days, capped at
//! [`MAX_PER_RUN`] messages, so a laptop never downloads years of mail.
//! After that each run asks for UIDs above the last one stored. A run
//! stores at most [`MAX_PER_RUN`] messages and reports `more` so the caller
//! can queue another run.

use std::path::Path;

use ps_core::{MailAccount, Result};
use ps_store::{Db, FolderState, NewMessage};
use ps_vault::SecretString;

use crate::imap::{self, ImapMailbox, Mailbox};
use crate::{parse, raw};

pub const INBOX: &str = "INBOX";
pub const FIRST_SYNC_DAYS: i64 = 30;
pub const MAX_PER_RUN: usize = 500;
/// Messages fetched per IMAP round trip.
const BATCH: usize = 25;
/// How many of the newest stored messages get their flags refreshed.
const FLAG_WINDOW: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Ids of messages stored by this run, oldest first.
    pub new_ids: Vec<String>,
    /// More new mail is waiting on the server.
    pub more: bool,
}

/// IMAP date for `SEARCH SINCE`, such as `29-Oct-2026`.
fn imap_date(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .format("%d-%b-%Y")
        .to_string()
}

/// Syncs one folder through any [`Mailbox`]. `now_ms` is passed in so
/// tests can pin the clock.
pub async fn sync_folder<M: Mailbox>(
    db: &Db,
    mail_dir: &Path,
    account_id: &str,
    folder: &str,
    mailbox: &mut M,
    now_ms: i64,
) -> Result<SyncReport> {
    let info = mailbox.examine(folder).await?;
    let state = db
        .folder_state(account_id, folder)
        .await?
        .filter(|s| s.uidvalidity == info.uidvalidity);

    let (mut uids, last_uid) = match state {
        Some(s) => {
            // `n:*` always matches the newest message, even below n.
            let found = mailbox.search(&format!("UID {}:*", s.last_uid + 1)).await?;
            (
                found
                    .into_iter()
                    .filter(|u| *u > s.last_uid)
                    .collect::<Vec<_>>(),
                s.last_uid,
            )
        }
        None => {
            let since = now_ms - FIRST_SYNC_DAYS * 24 * 3600 * 1000;
            let mut found = mailbox
                .search(&format!("SINCE {}", imap_date(since)))
                .await?;
            // First sync: keep only the newest ones.
            if found.len() > MAX_PER_RUN {
                found.drain(..found.len() - MAX_PER_RUN);
            }
            (found, 0)
        }
    };

    let more = uids.len() > MAX_PER_RUN;
    uids.truncate(MAX_PER_RUN);

    let mut report = SyncReport {
        new_ids: vec![],
        more,
    };
    let mut highest = last_uid;

    // Saving the position first, under a new UIDVALIDITY, clears old rows.
    if state.is_none() {
        db.set_folder_state(
            account_id,
            folder,
            FolderState {
                uidvalidity: info.uidvalidity,
                last_uid: 0,
            },
        )
        .await?;
    }

    for chunk in uids.chunks(BATCH) {
        let mut mails = mailbox.fetch(chunk).await?;
        mails.sort_by_key(|m| m.uid);
        for mail in mails {
            let hash = raw::store(mail_dir, &mail.body).await?;
            let p = parse::parse(&mail.body);
            let new = NewMessage {
                account_id: account_id.to_string(),
                folder: folder.to_string(),
                uidvalidity: info.uidvalidity,
                uid: mail.uid,
                message_id: p.message_id,
                in_reply_to: p.in_reply_to,
                from: p.from,
                to: p.to,
                cc: p.cc,
                subject: p.subject,
                sent_at: p.sent_at,
                snippet: p.snippet,
                body_text: p.body_text,
                body_html: p.body_html,
                attachments: p.attachments,
                raw_sha256: hash,
                flags: mail.flags,
            };
            if let Some(id) = db.insert_message(&new).await? {
                report.new_ids.push(id);
            }
            highest = highest.max(mail.uid);
        }
        // Save progress after every batch, so a dropped connection resumes here.
        db.set_folder_state(
            account_id,
            folder,
            FolderState {
                uidvalidity: info.uidvalidity,
                last_uid: highest,
            },
        )
        .await?;
    }

    // Skipped UIDs (deleted before we fetched them) still move the position
    // on. After a first sync, older mail outside the window is skipped for
    // good, so the position starts just below the server's next UID.
    let floor = if state.is_none() {
        info.uid_next.map(|n| n.saturating_sub(1)).unwrap_or(0)
    } else {
        0
    };
    let target = uids.last().copied().unwrap_or(0).max(floor);
    if let Some(max) = Some(target).filter(|m| *m > highest) {
        db.set_folder_state(
            account_id,
            folder,
            FolderState {
                uidvalidity: info.uidvalidity,
                last_uid: max,
            },
        )
        .await?;
        highest = max;
    }

    // Refresh read and replied flags on recent mail, so a reply sent from
    // another device takes the message off the needs reply list.
    if highest > 0 {
        let from = highest.saturating_sub(FLAG_WINDOW as u32 - 1).max(1);
        let window: Vec<u32> = (from..=highest).collect();
        let flags = mailbox.flags(&window).await?;
        db.update_flags(account_id, folder, info.uidvalidity, &flags)
            .await?;
    }

    Ok(report)
}

/// Connects to the account's server and syncs its inbox.
pub async fn sync_account(
    db: &Db,
    mail_dir: &Path,
    account: &MailAccount,
    password: &SecretString,
) -> Result<SyncReport> {
    let session = imap::connect(account, password).await?;
    let mut mb = ImapMailbox { session };
    let result = sync_folder(
        db,
        mail_dir,
        &account.id,
        INBOX,
        &mut mb,
        ps_store::now_ms(),
    )
    .await;
    let _ = tokio::time::timeout(crate::NETWORK_TIMEOUT, mb.session.logout()).await;
    if let Err(e) = &result {
        let _ = db
            .set_folder_error(&account.id, INBOX, &e.to_string())
            .await;
    }
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::imap::{RawMail, SelectInfo};
    use ps_core::{MailAccount, Security};
    use ps_store::{Flags, MailView, MessageQuery};
    use std::collections::BTreeMap;

    /// An in memory IMAP folder.
    #[derive(Default)]
    pub struct FakeMailbox {
        pub uidvalidity: u32,
        pub mails: BTreeMap<u32, (Flags, Vec<u8>)>,
        pub searches: Vec<String>,
    }

    impl FakeMailbox {
        pub fn add(&mut self, uid: u32, subject: &str) {
            let raw = format!(
                "From: Customer <c{uid}@customer.sg>\r\nSubject: {subject}\r\nMessage-ID: <{uid}@c>\r\n\r\nBody {uid}\r\n"
            );
            self.mails.insert(uid, (Flags::default(), raw.into_bytes()));
        }
    }

    impl Mailbox for FakeMailbox {
        async fn examine(&mut self, _folder: &str) -> Result<SelectInfo> {
            Ok(SelectInfo {
                uidvalidity: self.uidvalidity,
                exists: self.mails.len() as u32,
                uid_next: self.mails.keys().last().map(|u| u + 1).or(Some(1)),
            })
        }

        async fn search(&mut self, query: &str) -> Result<Vec<u32>> {
            self.searches.push(query.to_string());
            if let Some(range) = query.strip_prefix("UID ") {
                let start: u32 = range.trim_end_matches(":*").parse().unwrap();
                let mut out: Vec<u32> =
                    self.mails.keys().copied().filter(|u| *u >= start).collect();
                // Mimic the `n:*` quirk.
                if out.is_empty() {
                    out.extend(self.mails.keys().last().copied());
                }
                return Ok(out);
            }
            Ok(self.mails.keys().copied().collect())
        }

        async fn fetch(&mut self, uids: &[u32]) -> Result<Vec<RawMail>> {
            Ok(uids
                .iter()
                .filter_map(|u| {
                    self.mails.get(u).map(|(f, b)| RawMail {
                        uid: *u,
                        flags: *f,
                        body: b.clone(),
                    })
                })
                .collect())
        }

        async fn flags(&mut self, uids: &[u32]) -> Result<Vec<(u32, Flags)>> {
            Ok(uids
                .iter()
                .filter_map(|u| self.mails.get(u).map(|(f, _)| (*u, *f)))
                .collect())
        }
    }

    pub async fn setup() -> (Db, String, tempfile::TempDir) {
        let db = Db::open_in_memory().await.unwrap();
        let acc = db
            .save_account(&MailAccount {
                id: String::new(),
                address: "sales@example.com".into(),
                display_name: "Sales".into(),
                username: String::new(),
                imap_host: "mail.example.com".into(),
                imap_port: 993,
                imap_security: Security::Tls,
                smtp_host: "mail.example.com".into(),
                smtp_port: 465,
                smtp_security: Security::Tls,
            })
            .await
            .unwrap();
        (db, acc.id, tempfile::tempdir().unwrap())
    }

    async fn inbox(db: &Db) -> Vec<String> {
        db.messages(&MessageQuery {
            view: MailView::Inbox,
            category: None,
            search: None,
            limit: 1000,
            offset: 0,
        })
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.subject)
        .collect()
    }

    #[test]
    fn imap_dates_use_month_names() {
        assert_eq!(imap_date(1_795_743_000_000), "27-Nov-2026");
    }

    #[tokio::test]
    async fn first_sync_then_incremental() {
        let (db, acc, dir) = setup().await;
        let mut mb = FakeMailbox {
            uidvalidity: 1,
            ..Default::default()
        };
        mb.add(10, "one");
        mb.add(11, "two");

        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 1_795_743_000_000)
            .await
            .unwrap();
        assert_eq!(r.new_ids.len(), 2);
        assert!(!r.more);
        assert!(mb.searches[0].starts_with("SINCE 28-Oct-2026"));
        assert_eq!(
            db.folder_state(&acc, INBOX)
                .await
                .unwrap()
                .unwrap()
                .last_uid,
            11
        );

        // Nothing new: the n:* quirk returns UID 11 again, which is skipped.
        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        assert!(r.new_ids.is_empty());
        assert_eq!(mb.searches[1], "UID 12:*");

        mb.add(12, "three");
        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        assert_eq!(r.new_ids.len(), 1);
        assert_eq!(inbox(&db).await, ["three", "two", "one"]);

        // Raw files were written.
        let count = walk(dir.path());
        assert_eq!(count, 3);
    }

    fn walk(p: &Path) -> usize {
        std::fs::read_dir(p)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                if e.file_type().unwrap().is_dir() {
                    walk(&e.path())
                } else {
                    1
                }
            })
            .sum()
    }

    #[tokio::test]
    async fn empty_first_sync_still_skips_old_mail() {
        let (db, acc, dir) = setup().await;
        let mut mb = FakeMailbox {
            uidvalidity: 1,
            ..Default::default()
        };
        mb.add(40, "older than the window");
        // Pretend the SINCE search found nothing.
        struct Empty<'a>(&'a mut FakeMailbox);
        impl Mailbox for Empty<'_> {
            async fn examine(&mut self, f: &str) -> Result<SelectInfo> {
                self.0.examine(f).await
            }
            async fn search(&mut self, _q: &str) -> Result<Vec<u32>> {
                Ok(vec![])
            }
            async fn fetch(&mut self, u: &[u32]) -> Result<Vec<RawMail>> {
                self.0.fetch(u).await
            }
            async fn flags(&mut self, u: &[u32]) -> Result<Vec<(u32, Flags)>> {
                self.0.flags(u).await
            }
        }
        sync_folder(&db, dir.path(), &acc, INBOX, &mut Empty(&mut mb), 0)
            .await
            .unwrap();
        assert_eq!(
            db.folder_state(&acc, INBOX)
                .await
                .unwrap()
                .unwrap()
                .last_uid,
            40
        );
        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        assert!(r.new_ids.is_empty());
    }

    #[tokio::test]
    async fn uidvalidity_change_starts_over() {
        let (db, acc, dir) = setup().await;
        let mut mb = FakeMailbox {
            uidvalidity: 1,
            ..Default::default()
        };
        mb.add(5, "old numbering");
        sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();

        let mut mb = FakeMailbox {
            uidvalidity: 2,
            ..Default::default()
        };
        mb.add(1, "new numbering");
        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        assert_eq!(r.new_ids.len(), 1);
        assert_eq!(inbox(&db).await, ["new numbering"]);
        assert!(mb.searches[0].starts_with("SINCE"));
    }

    #[tokio::test]
    async fn caps_each_run_and_reports_more() {
        let (db, acc, dir) = setup().await;
        let mut mb = FakeMailbox {
            uidvalidity: 1,
            ..Default::default()
        };
        mb.add(1, "first");
        sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        for uid in 2..=(MAX_PER_RUN as u32 + 11) {
            mb.add(uid, "bulk");
        }
        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        assert_eq!(r.new_ids.len(), MAX_PER_RUN);
        assert!(r.more);
        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        assert_eq!(r.new_ids.len(), 10);
        assert!(!r.more);
    }

    #[tokio::test]
    async fn first_sync_keeps_only_the_newest() {
        let (db, acc, dir) = setup().await;
        let mut mb = FakeMailbox {
            uidvalidity: 1,
            ..Default::default()
        };
        for uid in 1..=(MAX_PER_RUN as u32 + 5) {
            mb.add(uid, "m");
        }
        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        assert_eq!(r.new_ids.len(), MAX_PER_RUN);
        assert!(!r.more);
        assert_eq!(
            db.folder_state(&acc, INBOX)
                .await
                .unwrap()
                .unwrap()
                .last_uid,
            MAX_PER_RUN as u32 + 5
        );
    }

    #[tokio::test]
    async fn replied_flag_comes_back_on_next_sync() {
        let (db, acc, dir) = setup().await;
        let mut mb = FakeMailbox {
            uidvalidity: 1,
            ..Default::default()
        };
        mb.add(3, "needs answer");
        let r = sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        let id = &r.new_ids[0];
        assert!(!db.message(id).await.unwrap().summary.answered);

        mb.mails.get_mut(&3).unwrap().0.answered = true;
        sync_folder(&db, dir.path(), &acc, INBOX, &mut mb, 0)
            .await
            .unwrap();
        assert!(db.message(id).await.unwrap().summary.answered);
    }
}
