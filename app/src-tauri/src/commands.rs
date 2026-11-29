//! Commands the UI can call. Each one is a thin wrapper over a `ps-*` crate.
//!
//! Secrets only ever go in: there is no command that returns a stored
//! password or API key to the UI.

use ps_core::Settings;
use ps_store::{Actor, AuditEntry, Job};
use ps_vault::SecretString;
use serde::Serialize;
use specta::Type;
use tauri::State;

use crate::AppState;

/// Error shape the UI receives.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CmdError {
    pub kind: String,
    pub message: String,
}

impl From<ps_core::Error> for CmdError {
    fn from(e: ps_core::Error) -> Self {
        let kind = match &e {
            ps_core::Error::Database(_) => "database",
            ps_core::Error::Vault(_) => "vault",
            ps_core::Error::Invalid(_) => "invalid",
            ps_core::Error::NotFound(_) => "notFound",
            ps_core::Error::Io(_) => "io",
            ps_core::Error::Json(_) => "json",
        };
        Self {
            kind: kind.into(),
            message: e.to_string(),
        }
    }
}

type CmdResult<T> = Result<T, CmdError>;

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub data_dir: String,
    pub database: String,
}

#[tauri::command]
#[specta::specta]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        data_dir: state.paths.root().display().to_string(),
        database: state.paths.database().display().to_string(),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_settings(state: State<'_, AppState>) -> CmdResult<Settings> {
    Ok(state.db.settings().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn save_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    Ok(state.db.save_settings(&settings).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn set_secret(state: State<'_, AppState>, name: String, value: String) -> CmdResult<()> {
    state.vault.set(&name, &SecretString::from(value))?;
    state
        .db
        .audit(Actor::User, "secret.set", Some(&name), None)
        .await?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn secret_exists(state: State<'_, AppState>, name: String) -> CmdResult<bool> {
    Ok(state.vault.exists(&name)?)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_secret(state: State<'_, AppState>, name: String) -> CmdResult<()> {
    state.vault.delete(&name)?;
    state
        .db
        .audit(Actor::User, "secret.delete", Some(&name), None)
        .await?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn recent_jobs(state: State<'_, AppState>, limit: u32) -> CmdResult<Vec<Job>> {
    Ok(state.jobs.recent(limit.min(200)).await?)
}

/// Queues a no op job, to check the worker from the UI.
#[tauri::command]
#[specta::specta]
pub async fn enqueue_ping(state: State<'_, AppState>) -> CmdResult<String> {
    Ok(state
        .jobs
        .enqueue("system.ping", serde_json::json!({}))
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn recent_audit(state: State<'_, AppState>, limit: u32) -> CmdResult<Vec<AuditEntry>> {
    Ok(state.db.recent_audit(limit.min(200)).await?)
}
