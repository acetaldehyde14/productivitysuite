//! Which POP3 messages sync has already seen.
//!
//! POP3 names each message with a UIDL string. Sync gives each stored one
//! a local number, used as `messages.uid`, so the rest of the app treats
//! POP3 mail like IMAP mail.

use std::collections::HashMap;

use ps_core::Result;

use crate::{db_err, now_ms, Db};

impl Db {
    /// Every UIDL seen for an account, with its local number. `None` means
    /// the first sync skipped it as too old.
    pub async fn pop3_known(&self, account_id: &str) -> Result<HashMap<String, Option<u32>>> {
        let rows: Vec<(String, Option<i64>)> =
            sqlx::query_as("SELECT uidl, local_uid FROM pop3_uidls WHERE account_id = ?")
                .bind(account_id)
                .fetch_all(self.pool())
                .await
                .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(u, n)| (u, n.map(|n| n as u32)))
            .collect())
    }

    /// The next free local number for an account. Starts at 1.
    pub async fn pop3_next_uid(&self, account_id: &str) -> Result<u32> {
        let max: Option<i64> =
            sqlx::query_scalar("SELECT MAX(local_uid) FROM pop3_uidls WHERE account_id = ?")
                .bind(account_id)
                .fetch_one(self.pool())
                .await
                .map_err(db_err)?;
        Ok(max.unwrap_or(0) as u32 + 1)
    }

    /// Records UIDLs as seen. A second record of the same UIDL keeps the first.
    pub async fn pop3_record(
        &self,
        account_id: &str,
        seen: &[(String, Option<u32>)],
    ) -> Result<()> {
        if seen.is_empty() {
            return Ok(());
        }
        let now = now_ms();
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        for (uidl, local) in seen {
            sqlx::query(
                "INSERT INTO pop3_uidls (account_id, uidl, local_uid, seen_at) VALUES (?, ?, ?, ?)
                 ON CONFLICT (account_id, uidl) DO NOTHING",
            )
            .bind(account_id)
            .bind(uidl)
            .bind(local.map(|n| n as i64))
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    /// Drops UIDLs that are no longer on the server. Stored mail stays.
    pub async fn pop3_forget(&self, account_id: &str, gone: &[String]) -> Result<()> {
        if gone.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        for uidl in gone {
            sqlx::query("DELETE FROM pop3_uidls WHERE account_id = ? AND uidl = ?")
                .bind(account_id)
                .bind(uidl)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    /// Forgets every UIDL for an account, so the next POP3 sync starts over.
    pub async fn pop3_reset(&self, account_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM pop3_uidls WHERE account_id = ?")
            .bind(account_id)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::mail::tests::account;
    use crate::Db;

    #[tokio::test]
    async fn records_numbers_forgets_and_resets() {
        let db = Db::open_in_memory().await.unwrap();
        let a = db.save_account(&account()).await.unwrap();
        assert!(db.pop3_known(&a.id).await.unwrap().is_empty());
        assert_eq!(db.pop3_next_uid(&a.id).await.unwrap(), 1);

        db.pop3_record(
            &a.id,
            &[
                ("old".into(), None),
                ("a".into(), Some(1)),
                ("b".into(), Some(2)),
            ],
        )
        .await
        .unwrap();
        // A repeat keeps the first number.
        db.pop3_record(&a.id, &[("a".into(), Some(9))])
            .await
            .unwrap();
        let known = db.pop3_known(&a.id).await.unwrap();
        assert_eq!(known.len(), 3);
        assert_eq!(known["a"], Some(1));
        assert_eq!(known["old"], None);
        assert_eq!(db.pop3_next_uid(&a.id).await.unwrap(), 3);

        db.pop3_forget(&a.id, &["old".into()]).await.unwrap();
        assert_eq!(db.pop3_known(&a.id).await.unwrap().len(), 2);

        db.pop3_reset(&a.id).await.unwrap();
        assert!(db.pop3_known(&a.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn deleting_the_account_removes_its_uidls() {
        let db = Db::open_in_memory().await.unwrap();
        let a = db.save_account(&account()).await.unwrap();
        db.pop3_record(&a.id, &[("a".into(), Some(1))])
            .await
            .unwrap();
        db.delete_account(&a.id).await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pop3_uidls")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(n, 0);
    }
}
