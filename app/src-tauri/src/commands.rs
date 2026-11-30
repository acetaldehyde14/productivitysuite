//! Commands the UI can call. Each one is a thin wrapper over a `ps-*` crate.
//!
//! Secrets only ever go in: there is no command that returns a stored
//! password or API key to the UI.

use ps_core::{AiSettings, MailAccount, Protocol, Settings};
use ps_store::{
    Actor, AuditEntry, Digest, Job, MailCounts, MessageDetail, MessageQuery, MessageSummary, Triage,
};
use ps_vault::SecretString;
use serde::Serialize;
use specta::Type;
use tauri::State;

use crate::{services, AppState};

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
            ps_core::Error::Mail(_) => "mail",
            ps_core::Error::Ai(_) => "ai",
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
    state.db.save_settings(&settings).await?;
    // The AI or the digest hour may have changed.
    services::schedule_digest(&state.db, &state.jobs).await?;
    state
        .jobs
        .enqueue_unique(services::TRIAGE, serde_json::json!({}))
        .await?;
    Ok(())
}

/// Runs a keychain call on a blocking thread. Keychain access can wait on
/// an unlock prompt, and on Linux it must not run on the async runtime.
async fn with_vault<T, F>(state: &AppState, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&dyn ps_vault::Vault) -> ps_core::Result<T> + Send + 'static,
{
    let vault = state.vault.clone();
    tauri::async_runtime::spawn_blocking(move || f(vault.as_ref()))
        .await
        .map_err(|e| CmdError {
            kind: "vault".into(),
            message: format!("keychain task failed: {e}"),
        })?
        .map_err(CmdError::from)
}

/// Records a keychain change. The change already happened, so an audit
/// failure gets its own error kind and the UI rechecks the key's state.
async fn audit_secret_change(state: &AppState, action: &str, name: &str) -> CmdResult<()> {
    state
        .db
        .audit(Actor::User, action, Some(name), None)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, action, name, "keychain change saved but audit write failed");
            CmdError {
                kind: "auditFailed".into(),
                message: format!("The keychain change was saved, but writing the audit log failed: {e}"),
            }
        })
}

#[tauri::command]
#[specta::specta]
pub async fn set_secret(state: State<'_, AppState>, name: String, value: String) -> CmdResult<()> {
    let key = name.clone();
    with_vault(&state, move |v| v.set(&key, &SecretString::from(value))).await?;
    audit_secret_change(&state, "secret.set", &name).await
}

#[tauri::command]
#[specta::specta]
pub async fn secret_exists(state: State<'_, AppState>, name: String) -> CmdResult<bool> {
    with_vault(&state, move |v| v.exists(&name)).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_secret(state: State<'_, AppState>, name: String) -> CmdResult<()> {
    let key = name.clone();
    with_vault(&state, move |v| v.delete(&key)).await?;
    audit_secret_change(&state, "secret.delete", &name).await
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
        .enqueue(services::PING, serde_json::json!({}))
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn recent_audit(state: State<'_, AppState>, limit: u32) -> CmdResult<Vec<AuditEntry>> {
    Ok(state.db.recent_audit(limit.min(200)).await?)
}

// ---- mail accounts ----

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    pub account: MailAccount,
    pub has_password: bool,
    /// Whether the separate SMTP password is saved. False when SMTP uses
    /// the incoming login.
    pub has_smtp_password: bool,
    #[specta(type = Option<f64>)]
    pub last_sync_at: Option<i64>,
    pub last_error: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub async fn list_accounts(state: State<'_, AppState>) -> CmdResult<Vec<AccountStatus>> {
    let mut out = Vec::new();
    for account in state.db.accounts().await? {
        let name = account.secret_name();
        let has_password = with_vault(&state, move |v| v.exists(&name))
            .await
            .unwrap_or(false);
        let has_smtp_password = if account.smtp_separate_login() {
            let name = account.smtp_secret_name();
            with_vault(&state, move |v| v.exists(&name))
                .await
                .unwrap_or(false)
        } else {
            false
        };
        let (last_sync_at, last_error) = match state.db.sync_status(&account.id).await? {
            Some((at, err)) => (Some(at), err),
            None => (None, None),
        };
        out.push(AccountStatus {
            account,
            has_password,
            has_smtp_password,
            last_sync_at,
            last_error,
        });
    }
    Ok(out)
}

/// Saves a typed secret, if any, and audits it.
async fn store_secret(state: &AppState, name: String, value: Option<String>) -> CmdResult<()> {
    if let Some(v) = value.filter(|p| !p.is_empty()) {
        let key = name.clone();
        with_vault(state, move |vault| vault.set(&key, &SecretString::from(v))).await?;
        audit_secret_change(state, "secret.set", &name).await?;
    }
    Ok(())
}

/// Moves a saved secret to a new keychain name.
async fn move_secret(state: &AppState, from: String, to: String) -> CmdResult<()> {
    if from == to {
        return Ok(());
    }
    let target = to.clone();
    let moved = with_vault(state, move |v| {
        if let Some(s) = v.get(&from)? {
            if !v.exists(&target)? {
                v.set(&target, &s)?;
            }
            v.delete(&from)?;
            return Ok(true);
        }
        Ok(false)
    })
    .await?;
    if moved {
        audit_secret_change(state, "secret.move", &to).await?;
    }
    Ok(())
}

/// Deletes a secret if it is there, and audits it when it was.
async fn remove_secret(state: &AppState, name: String) -> CmdResult<()> {
    let key = name.clone();
    let existed = with_vault(state, move |v| {
        let had = v.exists(&key)?;
        v.delete(&key)?;
        Ok(had)
    })
    .await?;
    if existed {
        audit_secret_change(state, "secret.delete", &name).await?;
    }
    Ok(())
}

/// Saves an account. Typed passwords go to the keychain. If the address
/// changed, saved passwords move to the new keychain names. Turning the
/// separate SMTP login off removes its password.
#[tauri::command]
#[specta::specta]
pub async fn save_account(
    state: State<'_, AppState>,
    account: MailAccount,
    password: Option<String>,
    smtp_password: Option<String>,
) -> CmdResult<MailAccount> {
    let before = if account.id.is_empty() {
        None
    } else {
        Some(state.db.account(&account.id).await?)
    };
    let saved = state.db.save_account(&account).await?;

    if let Some(b) = &before {
        move_secret(&state, b.secret_name(), saved.secret_name()).await?;
        move_secret(&state, b.smtp_secret_name(), saved.smtp_secret_name()).await?;
    }
    store_secret(&state, saved.secret_name(), password).await?;
    if saved.smtp_separate_login() {
        store_secret(&state, saved.smtp_secret_name(), smtp_password).await?;
    } else {
        remove_secret(&state, saved.smtp_secret_name()).await?;
    }

    state.watchers.start(&state.ctx, saved.clone());
    state
        .jobs
        .enqueue_unique(services::SYNC, serde_json::json!({ "accountId": saved.id }))
        .await?;
    Ok(saved)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_account(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let account = state.db.account(&id).await?;
    state.watchers.stop(&id);
    state.db.delete_account(&id).await?;
    remove_secret(&state, account.secret_name()).await?;
    remove_secret(&state, account.smtp_secret_name()).await?;
    services::emit(&state.ctx.app, "mail");
    Ok(())
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    /// Error text, or none when the incoming login (IMAP or POP3) works.
    pub incoming_error: Option<String>,
    pub smtp_error: Option<String>,
    /// Messages in the inbox, when the incoming login worked.
    pub inbox_count: Option<u32>,
}

/// Tries the incoming and SMTP logins. Uses typed passwords, or the saved
/// ones. Sends nothing and changes nothing on the server.
#[tauri::command]
#[specta::specta]
pub async fn test_account(
    state: State<'_, AppState>,
    account: MailAccount,
    password: Option<String>,
    smtp_password: Option<String>,
) -> CmdResult<ConnectionTest> {
    let account = account.normalized()?;
    let password = match password.filter(|p| !p.is_empty()) {
        Some(p) => SecretString::from(p),
        None => ps_mail::load_password(state.vault.clone(), &account).await?,
    };
    let smtp_password = if account.smtp_separate_login() {
        match smtp_password.filter(|p| !p.is_empty()) {
            Some(p) => Some(SecretString::from(p)),
            None => ps_mail::load_smtp_password(state.vault.clone(), &account)
                .await
                .ok(),
        }
    } else {
        Some(password.clone())
    };
    let incoming = async {
        match account.incoming_protocol {
            Protocol::Imap => ps_mail::imap::check(&account, &password).await,
            Protocol::Pop3 => ps_mail::pop3::check(&account, &password).await,
        }
    };
    let smtp = async {
        match &smtp_password {
            Some(pw) => ps_mail::smtp::check(&account, pw).await,
            None => Err(ps_core::Error::Invalid(format!(
                "enter the SMTP password for {}",
                account.smtp_username
            ))),
        }
    };
    let (incoming, smtp) = tokio::join!(incoming, smtp);
    Ok(ConnectionTest {
        inbox_count: incoming.as_ref().ok().copied(),
        incoming_error: incoming.err().map(|e| e.to_string()),
        smtp_error: smtp.err().map(|e| e.to_string()),
    })
}

#[tauri::command]
#[specta::specta]
pub async fn sync_now(state: State<'_, AppState>) -> CmdResult<u32> {
    Ok(services::sync_all(&state.db, &state.jobs).await? as u32)
}

// ---- messages ----

#[tauri::command]
#[specta::specta]
pub async fn list_messages(
    state: State<'_, AppState>,
    query: MessageQuery,
) -> CmdResult<Vec<MessageSummary>> {
    Ok(state.db.messages(&query).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn get_message(state: State<'_, AppState>, id: String) -> CmdResult<MessageDetail> {
    Ok(state.db.message(&id).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn mail_counts(state: State<'_, AppState>) -> CmdResult<MailCounts> {
    Ok(state.db.mail_counts().await?)
}

/// Marks a message done in the app. Nothing changes on the mail server.
#[tauri::command]
#[specta::specta]
pub async fn set_handled(state: State<'_, AppState>, id: String, handled: bool) -> CmdResult<()> {
    state.db.set_handled(&id, handled).await?;
    services::emit(&state.ctx.app, "mail");
    Ok(())
}

fn no_ai() -> CmdError {
    CmdError {
        kind: "noAi".into(),
        message: "Pick an AI provider in Settings first.".into(),
    }
}

/// Sorts one message again, right now.
#[tauri::command]
#[specta::specta]
pub async fn retriage(state: State<'_, AppState>, id: String) -> CmdResult<Triage> {
    let p = services::provider(&state.db, &state.vault)
        .await?
        .ok_or_else(no_ai)?;
    let business = state.db.settings().await?.business_name;
    let t = ps_agent::triage::triage_message(&state.db, p.as_ref(), &id, &business).await?;
    services::emit(&state.ctx.app, "mail");
    Ok(t)
}

// ---- digest and AI ----

#[tauri::command]
#[specta::specta]
pub async fn get_digest(state: State<'_, AppState>) -> CmdResult<Option<Digest>> {
    Ok(state.db.latest_digest().await?)
}

/// Builds a fresh digest now and returns it.
#[tauri::command]
#[specta::specta]
pub async fn rebuild_digest(state: State<'_, AppState>) -> CmdResult<Digest> {
    let p = services::provider(&state.db, &state.vault)
        .await
        .ok()
        .flatten();
    let d = ps_agent::digest::build_digest(&state.db, p.as_deref(), ps_store::now_ms()).await?;
    services::emit(&state.ctx.app, "digest");
    Ok(d)
}

/// Sends a tiny prompt to check the AI settings and key. Returns the reply.
#[tauri::command]
#[specta::specta]
pub async fn test_ai(state: State<'_, AppState>) -> CmdResult<String> {
    let p = services::provider(&state.db, &state.vault)
        .await?
        .ok_or_else(no_ai)?;
    let req = ps_llm::ChatRequest {
        max_tokens: 10,
        ..ps_llm::ChatRequest::new(vec![ps_llm::Message::user(
            "Reply with the single word OK.",
        )])
    };
    let reply = p.chat(&req).await?;
    Ok(format!(
        "{} replied: {}",
        p.model(),
        reply.trim().chars().take(60).collect::<String>()
    ))
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelList {
    pub models: Vec<String>,
    /// Why the provider's own list could not load. Suggestions still come back.
    pub error: Option<String>,
}

/// Lists the models a provider offers, for the picker in Settings. Takes
/// the unsaved form values, so the list updates as the user picks.
#[tauri::command]
#[specta::specta]
pub async fn list_models(
    state: State<'_, AppState>,
    ai: AiSettings,
    local_only: bool,
) -> CmdResult<ModelList> {
    let key = match ai.provider.secret_name() {
        Some(name) => with_vault(&state, move |v| v.get(name)).await?,
        None => None,
    };
    let (models, error) = ps_llm::list_models(&ai, local_only, key).await;
    Ok(ModelList { models, error })
}
