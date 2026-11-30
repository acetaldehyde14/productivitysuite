use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use ps_core::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;

use crate::db_err;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Handle to the app database. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Db {
    pool: SqlitePool,
}

impl Db {
    /// Opens or creates the database file and runs pending migrations.
    pub async fn open(path: &Path) -> Result<Self> {
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await
            .map_err(db_err)?;
        Self::migrate(pool).await
    }

    /// A private in memory database, for tests.
    pub async fn open_in_memory() -> Result<Self> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .map_err(db_err)?
            .foreign_keys(true);
        // One connection, because each in memory connection is its own database.
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(opts)
            .await
            .map_err(db_err)?;
        Self::migrate(pool).await
    }

    /// Runs pending migrations on one connection with foreign keys off, as
    /// SQLite's guide for rebuilding a table asks, then checks every key
    /// and turns them back on. The pragma is a no-op inside a transaction,
    /// so it has to be set here and not in a migration file.
    async fn migrate(pool: SqlitePool) -> Result<Self> {
        let mig_err = |e: sqlx::migrate::MigrateError| ps_core::Error::Database(e.to_string());
        let mut conn = pool.acquire().await.map_err(db_err)?;
        sqlx::query("PRAGMA foreign_keys = OFF")
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
        let ran = MIGRATOR.run(&mut *conn).await.map_err(mig_err);
        let broken: std::result::Result<Vec<(String,)>, _> =
            sqlx::query_as("SELECT \"table\" FROM pragma_foreign_key_check")
                .fetch_all(&mut *conn)
                .await;
        // Always turn keys back on, even after a failed run.
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
        ran?;
        if let Some((table,)) = broken.map_err(db_err)?.into_iter().next() {
            return Err(ps_core::Error::Database(format!(
                "migration left a broken reference in {table}"
            )));
        }
        drop(conn);
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn opens_file_and_reopens_without_rerunning_migrations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let db = Db::open(&path).await.unwrap();
        db.close().await;
        let db = Db::open(&path).await.unwrap();
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(n, 4);
    }

    /// 0004 rebuilds mail_accounts. Mail stored under an account before it
    /// must survive, and the old IMAP fields must carry over.
    #[tokio::test]
    async fn mail_account_rebuild_keeps_accounts_and_mail() {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(opts)
            .await
            .unwrap();
        let first_three = sqlx::migrate::Migrator {
            migrations: std::borrow::Cow::Owned(MIGRATOR.migrations[..3].to_vec()),
            ..sqlx::migrate::Migrator::DEFAULT
        };
        first_three.run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO mail_accounts VALUES ('a1', 'sales@example.com', 'Sales', 'Sales@example.com',
                 'mail.example.com', 143, 'starttls', 'mail.example.com', 465, 'tls', 1, 2)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO messages (id, account_id, folder, uidvalidity, uid, from_name, from_addr,
                 to_json, cc_json, subject, received_at, snippet, body_text, attachments_json, raw_sha256)
             VALUES ('m1', 'a1', 'INBOX', 7, 1, '', 'c@x.sg', '[]', '[]', 'Hi', 1, '', '', '[]', 'h')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let db = Db::migrate(pool).await.unwrap();
        let a = db.account("a1").await.unwrap();
        assert_eq!(a.incoming_protocol, ps_core::Protocol::Imap);
        assert_eq!(a.incoming_port, 143);
        assert_eq!(a.incoming_security, ps_core::Security::StartTls);
        assert_eq!(a.username, "Sales@example.com");
        assert!(a.smtp_username.is_empty());
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(n, 1);
        // Foreign keys are back on: deleting the account removes its mail.
        db.delete_account("a1").await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(n, 0);
    }
}
