use ps_core::{Result, Settings};

use crate::audit::insert_audit;
use crate::{db_err, now_ms, Actor, Db};

const KEY: &str = "app";

impl Db {
    /// Loads settings, or the defaults if none were saved yet.
    pub async fn settings(&self) -> Result<Settings> {
        let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = ?")
            .bind(KEY)
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?;
        match row {
            Some((json,)) => Ok(serde_json::from_str(&json)?),
            None => Ok(Settings::default()),
        }
    }

    /// Validates and saves settings, and records the change in the audit log.
    /// Both writes happen in one transaction, so a save is never unaudited.
    pub async fn save_settings(&self, settings: &Settings) -> Result<()> {
        settings.validate()?;
        let json = serde_json::to_string(settings)?;
        let mut tx = self.pool().begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, ?)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(KEY)
        .bind(&json)
        .bind(now_ms())
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        insert_audit(
            &mut *tx,
            Actor::User,
            "settings.update",
            None,
            Some(serde_json::to_value(settings)?),
        )
        .await?;
        tx.commit().await.map_err(db_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn defaults_then_round_trip() {
        let db = Db::open_in_memory().await.unwrap();
        assert_eq!(db.settings().await.unwrap(), Settings::default());

        let s = Settings {
            business_name: "Acme Supplies".into(),
            gst: ps_core::GstSettings {
                enabled: true,
                registration_no: "M90312345X".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        db.save_settings(&s).await.unwrap();
        assert_eq!(db.settings().await.unwrap(), s);

        let log = db.recent_audit(10).await.unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].action, "settings.update");
    }

    #[tokio::test]
    async fn invalid_settings_are_not_saved() {
        let db = Db::open_in_memory().await.unwrap();
        let mut s = Settings::default();
        s.gst.enabled = true; // no registration number
        assert!(db.save_settings(&s).await.is_err());
        assert_eq!(db.settings().await.unwrap(), Settings::default());
    }
}
