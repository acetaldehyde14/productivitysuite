//! Commands the UI can call. Each one is a thin wrapper over a `ps-*` crate.
//!
//! Secrets only ever go in: there is no command that returns a stored
//! password or API key to the UI.

use ps_core::import::{SheetKind, SheetMapping};
use ps_core::pricing::PriceQuote;
use ps_core::{
    AiSettings, Customer, Lookup, LookupKind, MailAccount, PriceRule, PriceTier, Product, Protocol,
    QuestionStatus, Settings, StockLevel,
};
use ps_index::{Drive, FileHit};
use ps_store::{
    Actor, AuditEntry, BusinessCounts, CustomerRow, Digest, DocumentInfo, DraftContent,
    ImportReport, IndexRoot, Job, MailCounts, MessageDetail, MessageQuery, MessageSummary,
    ProductQuery, ProductRow, Question, ReplyDraft, ReviewCounts, StockMovement, Triage,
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

/// A message's HTML for the reader.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MessageHtml {
    pub html: String,
    /// True when remote pictures were left out.
    pub blocked_remote: bool,
}

/// The HTML body to show. Remote pictures load when the user turned them
/// on in Settings, or asked for them on this message with `show_remote`.
/// They are read again from the raw `.eml`, because the stored copy never
/// keeps them. Scripts are never kept. `None` for plain text mail.
#[tauri::command]
#[specta::specta]
pub async fn message_html(
    state: State<'_, AppState>,
    id: String,
    show_remote: bool,
) -> CmdResult<Option<MessageHtml>> {
    let stored = state.db.message(&id).await?;
    let Some(stored_html) = stored.body_html else {
        return Ok(None);
    };
    let remote = show_remote || state.db.settings().await?.mail.remote_images;
    let hash = state.db.raw_hash(&id).await?;
    let path = ps_mail::raw::path_for(&state.ctx.mail_dir, &hash);
    // Reading and parsing a big message is blocking work.
    let read = tauri::async_runtime::spawn_blocking(move || {
        std::fs::read(&path).map(|raw| ps_mail::parse::view_html(&raw, remote))
    })
    .await;
    let fresh = match read {
        Ok(Ok(html)) => html,
        Ok(Err(e)) => {
            tracing::warn!(message = %id, error = %e, "raw mail file missing, showing the stored copy");
            None
        }
        Err(e) => {
            tracing::warn!(message = %id, error = %e, "could not read the raw mail");
            None
        }
    };
    Ok(Some(match fresh {
        Some(c) => MessageHtml {
            html: c.html,
            blocked_remote: c.blocked_remote,
        },
        None => MessageHtml {
            html: stored_html,
            blocked_remote: false,
        },
    }))
}

/// Opens a link from a mail in the default browser or mail app. Only
/// http, https and mailto links, and only when links are turned on.
#[tauri::command]
#[specta::specta]
pub async fn open_mail_link(state: State<'_, AppState>, url: String) -> CmdResult<()> {
    if !state.db.settings().await?.mail.open_links {
        return Err(CmdError {
            kind: "invalid".into(),
            message: "Opening links from mail is turned off in Settings.".into(),
        });
    }
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:"))
        || url.chars().any(char::is_control)
    {
        return Err(CmdError {
            kind: "invalid".into(),
            message: "Only web and email links can be opened.".into(),
        });
    }
    use tauri_plugin_opener::OpenerExt;
    state
        .ctx
        .app
        .opener()
        .open_url(url, None::<&str>)
        .map_err(|e| CmdError {
            kind: "io".into(),
            message: format!("could not open the link: {e}"),
        })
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

// ---- customers, products, stock and prices ----
//
// The UI changes business data only through these commands, and each
// change is audited in the store. Prices are worked out in Rust.

fn changed(state: &AppState) {
    services::emit(&state.ctx.app, "business");
}

#[tauri::command]
#[specta::specta]
pub async fn business_counts(state: State<'_, AppState>) -> CmdResult<BusinessCounts> {
    Ok(state.db.business_counts().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn list_customers(
    state: State<'_, AppState>,
    search: Option<String>,
) -> CmdResult<Vec<CustomerRow>> {
    Ok(state.db.customers(search.as_deref(), 2000).await?)
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CustomerDetail {
    pub row: CustomerRow,
    /// Recent mail from this customer's address or domains.
    pub messages: Vec<MessageSummary>,
}

#[tauri::command]
#[specta::specta]
pub async fn get_customer(state: State<'_, AppState>, id: String) -> CmdResult<CustomerDetail> {
    Ok(CustomerDetail {
        row: state.db.customer(&id).await?,
        messages: state.db.customer_messages(&id, 20).await?,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn save_customer(state: State<'_, AppState>, customer: Customer) -> CmdResult<Customer> {
    let c = state.db.save_customer(&customer).await?;
    changed(&state);
    Ok(c)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_customer(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.delete_customer(&id).await?;
    changed(&state);
    Ok(())
}

/// The customer a sender belongs to, for the mail reader.
#[tauri::command]
#[specta::specta]
pub async fn customer_for_email(
    state: State<'_, AppState>,
    address: String,
) -> CmdResult<Option<CustomerRow>> {
    Ok(state.db.customer_for_address(&address).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn list_products(
    state: State<'_, AppState>,
    query: ProductQuery,
) -> CmdResult<Vec<ProductRow>> {
    Ok(state.db.products(&query).await?)
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProductDetail {
    pub row: ProductRow,
    pub stock: Vec<StockLevel>,
    pub movements: Vec<StockMovement>,
    /// Rules that can apply: the product's own, its category's, and
    /// those for every product.
    pub rules: Vec<PriceRule>,
}

#[tauri::command]
#[specta::specta]
pub async fn get_product(state: State<'_, AppState>, id: String) -> CmdResult<ProductDetail> {
    Ok(ProductDetail {
        row: state.db.product(&id).await?,
        stock: state.db.stock_levels(&id).await?,
        movements: state.db.stock_movements(&id, 30).await?,
        rules: state.db.price_rules(Some(&id)).await?,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn save_product(state: State<'_, AppState>, product: Product) -> CmdResult<Product> {
    let p = state.db.save_product(&product).await?;
    changed(&state);
    Ok(p)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_product(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.delete_product(&id).await?;
    changed(&state);
    Ok(())
}

/// Sets the counted stock at one location. Returns the change.
#[tauri::command]
#[specta::specta]
pub async fn set_stock(
    state: State<'_, AppState>,
    product_id: String,
    location: String,
    on_hand: u32,
    note: Option<String>,
) -> CmdResult<f64> {
    let change = state
        .db
        .set_stock(&product_id, &location, on_hand as i64, note.as_deref())
        .await?;
    changed(&state);
    Ok(change as f64)
}

#[tauri::command]
#[specta::specta]
pub async fn list_categories(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    Ok(state.db.categories().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn list_tiers(state: State<'_, AppState>) -> CmdResult<Vec<PriceTier>> {
    Ok(state.db.tiers().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn save_tier(
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
) -> CmdResult<PriceTier> {
    let t = state.db.save_tier(id.as_deref(), &name).await?;
    changed(&state);
    Ok(t)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_tier(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.delete_tier(&id).await?;
    changed(&state);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn list_price_rules(state: State<'_, AppState>) -> CmdResult<Vec<PriceRule>> {
    Ok(state.db.price_rules(None).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn save_price_rule(state: State<'_, AppState>, rule: PriceRule) -> CmdResult<PriceRule> {
    let r = state.db.save_price_rule(&rule).await?;
    changed(&state);
    Ok(r)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_price_rule(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.delete_price_rule(&id).await?;
    changed(&state);
    Ok(())
}

/// What a customer pays for `qty` units today, and which rule set it.
#[tauri::command]
#[specta::specta]
pub async fn price_check(
    state: State<'_, AppState>,
    product_id: String,
    customer_id: Option<String>,
    qty: u32,
) -> CmdResult<PriceQuote> {
    Ok(state
        .db
        .price(
            &product_id,
            customer_id.as_deref(),
            qty as i64,
            ps_store::now_ms(),
        )
        .await?)
}

// ---- spreadsheet import ----

/// Where a sheet's suggested mapping came from.
#[derive(Debug, Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MappingSource {
    /// Confirmed by the user on an earlier import of this layout.
    Saved,
    Ai,
    /// Matched from header names, because AI is off or its answer was unusable.
    Guess,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SheetPreview {
    pub name: String,
    pub header_row: u32,
    pub headers: Vec<String>,
    pub sample_rows: Vec<Vec<String>>,
    pub row_count: u32,
    pub mapping: SheetMapping,
    pub source: MappingSource,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub file_name: String,
    pub sheets: Vec<SheetPreview>,
    /// Set when the AI could not be asked, with the reason.
    pub ai_note: Option<String>,
}

fn spreadsheet_path(path: &str) -> CmdResult<std::path::PathBuf> {
    let p = std::path::PathBuf::from(path);
    let ext = p
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !p.is_absolute() || !p.is_file() || !ps_index::sheet::is_spreadsheet(&ext) {
        return Err(
            ps_core::Error::Invalid("pick an Excel, OpenDocument or CSV file".into()).into(),
        );
    }
    Ok(p)
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

async fn read_sheets(p: std::path::PathBuf) -> CmdResult<Vec<ps_index::SheetData>> {
    tauri::async_runtime::spawn_blocking(move || ps_index::read_workbook(&p))
        .await
        .map_err(|e| CmdError {
            kind: "io".into(),
            message: format!("reading the file failed: {e}"),
        })?
        .map_err(CmdError::from)
}

/// Reads a spreadsheet the user picked and suggests a mapping per sheet:
/// the saved one for a known layout, else the AI's, else a guess.
#[tauri::command]
#[specta::specta]
pub async fn preview_import(state: State<'_, AppState>, path: String) -> CmdResult<ImportPreview> {
    let p = spreadsheet_path(&path)?;
    let sheets = read_sheets(p.clone()).await?;
    if sheets.is_empty() {
        return Err(ps_core::Error::Invalid("the file has no sheets with data".into()).into());
    }

    let mut mappings: Vec<Option<(SheetMapping, MappingSource)>> = Vec::new();
    for s in &sheets {
        let saved = state.db.saved_mapping(&s.fingerprint()).await?;
        mappings.push(
            saved
                .filter(|m| m.columns.len() == s.headers.len())
                .map(|m| (m, MappingSource::Saved)),
        );
    }

    let mut ai_note = None;
    let unmapped: Vec<usize> = (0..sheets.len())
        .filter(|i| mappings[*i].is_none())
        .collect();
    if !unmapped.is_empty() {
        match services::provider(&state.db, &state.vault).await {
            Ok(Some(p)) => {
                let samples: Vec<ps_agent::mapping::SheetSample> = unmapped
                    .iter()
                    .map(|i| ps_agent::mapping::SheetSample {
                        name: &sheets[*i].name,
                        headers: &sheets[*i].headers,
                        rows: &sheets[*i].rows,
                    })
                    .collect();
                match ps_agent::mapping::suggest(p.as_ref(), &samples).await {
                    Ok(out) => {
                        for (i, (m, from_ai)) in unmapped.iter().zip(out) {
                            let src = if from_ai {
                                MappingSource::Ai
                            } else {
                                MappingSource::Guess
                            };
                            mappings[*i] = Some((m, src));
                        }
                    }
                    Err(e) => ai_note = Some(format!("The AI could not map the sheets: {e}")),
                }
            }
            Ok(None) => ai_note = Some("AI is off, so columns were matched by their names.".into()),
            Err(e) => ai_note = Some(format!("The AI is not available: {e}")),
        }
    }

    let sheets = sheets
        .into_iter()
        .zip(mappings)
        .map(|(s, m)| {
            let (mapping, source) = m.unwrap_or_else(|| {
                (
                    ps_core::import::guess_mapping(&s.name, &s.headers),
                    MappingSource::Guess,
                )
            });
            SheetPreview {
                row_count: s
                    .rows
                    .iter()
                    .filter(|r| r.iter().any(|c| !c.is_empty()))
                    .count() as u32,
                sample_rows: s.rows.iter().take(8).cloned().collect(),
                name: s.name,
                header_row: s.header_row,
                headers: s.headers,
                mapping,
                source,
            }
        })
        .collect();
    Ok(ImportPreview {
        file_name: file_name(&p),
        sheets,
        ai_note,
    })
}

/// Imports every row with the mappings the user confirmed, in one
/// transaction. Saves the mappings so the next import of the same layout
/// needs no AI call.
#[tauri::command]
#[specta::specta]
pub async fn run_import(
    state: State<'_, AppState>,
    path: String,
    mappings: Vec<SheetMapping>,
) -> CmdResult<ImportReport> {
    let p = spreadsheet_path(&path)?;
    let name = file_name(&p);
    let sheets = read_sheets(p).await?;
    let gst_rate = state.db.settings().await?.gst.rate_bp;
    let mut batches = Vec::new();
    let mut problems = Vec::new();
    let mut to_save = Vec::new();
    for m in mappings.iter().filter(|m| m.kind != SheetKind::Skip) {
        let sheet = sheets.iter().find(|s| s.name == m.sheet).ok_or_else(|| {
            ps_core::Error::Invalid(format!("the file has no sheet called {}", m.sheet))
        })?;
        if m.columns.len() != sheet.headers.len() {
            return Err(ps_core::Error::Invalid(format!(
                "sheet {} changed since the preview. Open it again.",
                m.sheet
            ))
            .into());
        }
        let parsed = ps_core::import::parse_rows(m, &sheet.rows, sheet.first_row, gst_rate)?;
        problems.extend(parsed.problems);
        batches.push(ps_store::SheetRecords {
            sheet: m.sheet.clone(),
            records: parsed.records,
        });
        to_save.push((sheet.fingerprint(), m.validated()?));
    }
    // Skipped sheets are remembered too, so they stay skipped.
    for m in mappings.iter().filter(|m| m.kind == SheetKind::Skip) {
        if let Some(s) = sheets.iter().find(|s| s.name == m.sheet) {
            to_save.push((s.fingerprint(), m.clone()));
        }
    }
    let mut report = state.db.apply_import(&name, batches).await?;
    for (fp, m) in to_save {
        state.db.save_mapping(&fp, &name, &m).await?;
    }
    problems.append(&mut report.problems);
    problems.sort_by(|a, b| a.sheet.cmp(&b.sheet).then(a.row.cmp(&b.row)));
    report.problems = problems;
    changed(&state);
    Ok(report)
}

// ---- indexed folders and search ----

#[tauri::command]
#[specta::specta]
pub async fn list_index_roots(state: State<'_, AppState>) -> CmdResult<Vec<IndexRoot>> {
    Ok(state.db.index_roots().await?)
}

/// Adds a folder the user picked and starts indexing it.
#[tauri::command]
#[specta::specta]
pub async fn add_index_root(state: State<'_, AppState>, path: String) -> CmdResult<String> {
    let p = std::path::PathBuf::from(&path);
    let canonical = tauri::async_runtime::spawn_blocking(move || {
        if !p.is_absolute() {
            return Err(ps_core::Error::Invalid("pick a folder".into()));
        }
        let c = p.canonicalize()?;
        if !c.is_dir() {
            return Err(ps_core::Error::Invalid("pick a folder, not a file".into()));
        }
        Ok(c)
    })
    .await
    .map_err(|e| CmdError {
        kind: "io".into(),
        message: format!("checking the folder failed: {e}"),
    })??;
    let mut shown = canonical.display().to_string();
    // Windows canonical paths start with \\?\, which people do not expect.
    if let Some(rest) = shown.strip_prefix(r"\\?\") {
        shown = rest.to_string();
    }
    let id = state.db.add_index_root(&shown).await?;
    state
        .jobs
        .enqueue_unique(services::INDEX, serde_json::json!({ "rootId": id }))
        .await?;
    services::emit(&state.ctx.app, "index");
    Ok(id)
}

/// Stops indexing a folder. Files on disk are not touched.
#[tauri::command]
#[specta::specta]
pub async fn remove_index_root(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.remove_index_root(&id).await?;
    services::emit(&state.ctx.app, "index");
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn rescan_index(state: State<'_, AppState>) -> CmdResult<u32> {
    Ok(services::index_all(&state.db, &state.jobs).await? as u32)
}

#[tauri::command]
#[specta::specta]
pub async fn list_documents(
    state: State<'_, AppState>,
    root_id: String,
) -> CmdResult<Vec<DocumentInfo>> {
    Ok(state.db.documents(&root_id, 2000).await?)
}

/// Opens an indexed file in its default app. Files are reached by id, so
/// only files the index found in the user's folders can be opened.
#[tauri::command]
#[specta::specta]
pub async fn open_document(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let path = state.db.document_path(&id).await?;
    state
        .ctx
        .app
        .opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|e| CmdError {
            kind: "io".into(),
            message: format!("could not open the file: {e}"),
        })
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub products: Vec<ProductRow>,
    pub customers: Vec<CustomerRow>,
    pub files: Vec<FileHit>,
}

/// One search box over products, customers and indexed files.
#[tauri::command]
#[specta::specta]
pub async fn search_all(
    state: State<'_, AppState>,
    text: String,
    limit: u32,
) -> CmdResult<SearchResults> {
    let limit = limit.clamp(1, 50) as usize;
    let e = state.ctx.embedder.as_ref();
    let (products, files) = tokio::join!(
        ps_index::search_products(&state.db, e, &text, limit),
        ps_index::search_files(&state.db, e, &text, limit, 1),
    );
    let mut customers = state.db.customers(Some(&text), limit as u32).await?;
    customers.truncate(limit);
    Ok(SearchResults {
        products: products?,
        customers,
        files: files?,
    })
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

// ---- reply drafts ----
//
// The AI writes drafts. Only these user commands edit, approve, send or
// throw them away. Sending checks approval and the content hash in the
// store before anything reaches SMTP.

fn review_changed(state: &AppState) {
    services::emit(&state.ctx.app, "review");
    services::emit(&state.ctx.app, "mail");
}

/// Drafts a reply to one message now, with the user's optional notes on
/// what it should say. Replaces any open draft for that message.
#[tauri::command]
#[specta::specta]
pub async fn draft_reply(
    state: State<'_, AppState>,
    message_id: String,
    instructions: Option<String>,
) -> CmdResult<ReplyDraft> {
    let p = services::provider(&state.db, &state.vault)
        .await?
        .ok_or_else(no_ai)?;
    let settings = state.db.settings().await?;
    let headers = state.db.reply_headers(&message_id).await?;
    let account = state.db.account(&headers.account_id).await?;
    let opts = ps_agent::reply::DraftOptions {
        business_name: settings.business_name,
        sender_name: account.display_name,
        currency: settings.currency,
        gst: settings.gst,
        instructions: instructions.unwrap_or_default(),
    };
    let d = ps_agent::reply::draft_reply(
        &state.db,
        p.as_ref(),
        state.ctx.embedder.as_ref(),
        &message_id,
        &opts,
    )
    .await?;
    review_changed(&state);
    Ok(d)
}

/// The draft in play for a message, if any.
#[tauri::command]
#[specta::specta]
pub async fn get_draft(
    state: State<'_, AppState>,
    message_id: String,
) -> CmdResult<Option<ReplyDraft>> {
    Ok(state.db.latest_draft(&message_id).await?)
}

/// Drafts waiting on the user.
#[tauri::command]
#[specta::specta]
pub async fn list_drafts(state: State<'_, AppState>) -> CmdResult<Vec<ReplyDraft>> {
    Ok(state.db.open_drafts(200).await?)
}

/// Saves the user's edits. An approved draft goes back to draft.
#[tauri::command]
#[specta::specta]
pub async fn save_draft(
    state: State<'_, AppState>,
    id: String,
    content: DraftContent,
) -> CmdResult<ReplyDraft> {
    let d = state.db.update_draft(&id, &content).await?;
    services::emit(&state.ctx.app, "review");
    Ok(d)
}

#[tauri::command]
#[specta::specta]
pub async fn approve_draft(state: State<'_, AppState>, id: String) -> CmdResult<ReplyDraft> {
    let d = state.db.approve_draft(&id).await?;
    services::emit(&state.ctx.app, "review");
    Ok(d)
}

/// Sends an approved draft through the account's SMTP server. The store
/// refuses unless the draft is approved and unchanged since.
#[tauri::command]
#[specta::specta]
pub async fn send_draft(state: State<'_, AppState>, id: String) -> CmdResult<ReplyDraft> {
    let d = state.db.claim_for_send(&id).await?;
    let outcome = async {
        let account = state.db.account(&d.account_id).await?;
        let headers = state.db.reply_headers(&d.message_id).await?;
        let password = ps_mail::load_smtp_password(state.vault.clone(), &account).await?;
        let mail = ps_mail::smtp::Outgoing {
            to: d.to.clone(),
            cc: d.cc.clone(),
            subject: d.subject.clone(),
            body: d.body.clone(),
            in_reply_to: headers.message_id,
            references: headers.in_reply_to,
        };
        ps_mail::smtp::send(&account, &password, &mail).await
    }
    .await;
    let failed = outcome.as_ref().err().map(|e| e.to_string());
    let d = state
        .db
        .finish_send(&id, outcome.map_err(|e| e.to_string()))
        .await?;
    review_changed(&state);
    match failed {
        Some(message) => Err(CmdError {
            kind: "mail".into(),
            message,
        }),
        None => Ok(d),
    }
}

/// Puts an approved draft, or one stuck mid send, back to draft.
#[tauri::command]
#[specta::specta]
pub async fn reopen_draft(state: State<'_, AppState>, id: String) -> CmdResult<ReplyDraft> {
    let d = state.db.reopen_draft(&id).await?;
    services::emit(&state.ctx.app, "review");
    Ok(d)
}

#[tauri::command]
#[specta::specta]
pub async fn discard_draft(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.discard_draft(&id).await?;
    review_changed(&state);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn review_counts(state: State<'_, AppState>) -> CmdResult<ReviewCounts> {
    Ok(state.db.review_counts().await?)
}

// ---- lookups and questions ----

/// Looks up a price or fact in the product list, earlier answers and the
/// indexed folders. When nothing settles it, a question is saved for the
/// user to answer.
#[tauri::command]
#[specta::specta]
pub async fn lookup(
    state: State<'_, AppState>,
    kind: LookupKind,
    item: String,
    qty: u32,
    customer_id: Option<String>,
) -> CmdResult<Lookup> {
    let l = ps_agent::lookup::lookup(
        &state.db,
        state.ctx.embedder.as_ref(),
        &ps_agent::lookup::LookupRequest {
            kind,
            item: &item,
            question: "",
            qty: qty.max(1) as i64,
            customer_id: customer_id.as_deref(),
            message_id: None,
            ask: true,
        },
    )
    .await?;
    if l.question_id.is_some() {
        services::emit(&state.ctx.app, "review");
    }
    Ok(l)
}

#[tauri::command]
#[specta::specta]
pub async fn list_questions(
    state: State<'_, AppState>,
    status: Option<QuestionStatus>,
) -> CmdResult<Vec<Question>> {
    Ok(state.db.questions(status, 300).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn questions_by_ids(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> CmdResult<Vec<Question>> {
    Ok(state.db.questions_by_ids(&ids).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn answer_question(
    state: State<'_, AppState>,
    id: String,
    answer: String,
) -> CmdResult<Question> {
    let q = state.db.answer_question(&id, &answer).await?;
    services::emit(&state.ctx.app, "review");
    Ok(q)
}

#[tauri::command]
#[specta::specta]
pub async fn dismiss_question(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.dismiss_question(&id).await?;
    services::emit(&state.ctx.app, "review");
    Ok(())
}

/// Drives and top folders the user can add for search in one click.
#[tauri::command]
#[specta::specta]
pub async fn list_drives() -> CmdResult<Vec<Drive>> {
    tauri::async_runtime::spawn_blocking(ps_index::list_drives)
        .await
        .map_err(|e| CmdError {
            kind: "io".into(),
            message: format!("listing drives failed: {e}"),
        })
}

// ---- quotes and invoices ----

/// One document with its Rust computed totals.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocView {
    pub doc: ps_store::Document,
    pub totals: ps_core::Totals,
}

/// What uploading a file made, and what to check.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocImport {
    pub id: String,
    pub warnings: Vec<String>,
    pub found_logo: bool,
}

/// A proposed edit and the version it was made from.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocProposal {
    pub proposal: ps_agent::docs::Proposal,
    pub totals: ps_core::Totals,
    #[specta(type = f64)]
    pub base_version: i64,
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn blocking_err(e: impl std::fmt::Display) -> CmdError {
    CmdError {
        kind: "io".into(),
        message: format!("background task failed: {e}"),
    }
}

/// Reads a picture file for a logo.
fn read_logo(path: &str) -> CmdResult<ps_store::Logo> {
    let lower = path.to_ascii_lowercase();
    let mime = if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else {
        return Err(ps_core::Error::Invalid("pick a PNG or JPEG picture".into()).into());
    };
    let bytes = std::fs::read(path).map_err(ps_core::Error::from)?;
    Ok(ps_store::Logo {
        bytes,
        mime: mime.into(),
    })
}

#[tauri::command]
#[specta::specta]
pub async fn list_docs(state: State<'_, AppState>) -> CmdResult<Vec<ps_store::DocSummary>> {
    Ok(state.db.list_docs().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn get_doc(state: State<'_, AppState>, id: String) -> CmdResult<DocView> {
    let doc = state.db.doc(&id).await?;
    let totals = doc.data.totals()?;
    Ok(DocView { doc, totals })
}

/// The pages as SVG, laid out exactly as the PDF will be. With `data`, a
/// proposed version is shown instead of the saved one.
#[tauri::command]
#[specta::specta]
pub async fn doc_pages(
    state: State<'_, AppState>,
    id: String,
    data: Option<ps_core::DocData>,
) -> CmdResult<Vec<String>> {
    let data = match data {
        Some(d) => d,
        None => state.db.doc(&id).await?.data,
    };
    let logo = state.db.document_logo(&id).await?;
    let out = tauri::async_runtime::spawn_blocking(move || {
        ps_docs::render(
            &data,
            logo.as_ref().map(|l| (l.bytes.as_slice(), l.mime.as_str())),
            ps_docs::Output::Svg,
        )
    })
    .await
    .map_err(blocking_err)??;
    match out {
        ps_docs::Rendered::Svg(pages) => Ok(pages),
        ps_docs::Rendered::Pdf(_) => unreachable!("asked for SVG"),
    }
}

/// Reads a quote or invoice from a PDF, Word or text file with the AI.
/// Prices are only kept when printed in the file; see `ps_agent::docs`.
#[tauri::command]
#[specta::specta]
pub async fn import_doc(state: State<'_, AppState>, path: String) -> CmdResult<DocImport> {
    let p = services::provider(&state.db, &state.vault)
        .await?
        .ok_or_else(no_ai)?;
    let file = std::path::PathBuf::from(&path);
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "pdf" | "docx" | "txt") {
        return Err(ps_core::Error::Invalid("pick a PDF, Word (.docx) or text file".into()).into());
    }
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (text, logo) = tauri::async_runtime::spawn_blocking(move || -> ps_core::Result<_> {
        let bytes = std::fs::read(&file)?;
        if bytes.len() as u64 > ps_index::extract::MAX_FILE_BYTES {
            return Err(ps_core::Error::Invalid("the file is too large".into()));
        }
        let pages =
            ps_index::extract::extract(&file, &ext, &bytes).map_err(ps_core::Error::Invalid)?;
        let text = pages
            .into_iter()
            .map(|p| p.text)
            .collect::<Vec<_>>()
            .join("\n");
        let logo = (ext == "pdf")
            .then(|| ps_docs::logo::extract(&bytes))
            .flatten()
            .map(|p| ps_store::Logo {
                bytes: p.bytes,
                mime: p.mime.into(),
            });
        Ok((text, logo))
    })
    .await
    .map_err(blocking_err)??;
    let currency = state.db.settings().await?.currency;
    let read = ps_agent::docs::read_document(p.as_ref(), &text, &today(), &currency).await?;
    let found_logo = logo.is_some();
    let id = state
        .db
        .create_document(&read.data, logo, &name, false, &format!("Read from {name}"))
        .await?;
    Ok(DocImport {
        id,
        warnings: read.warnings,
        found_logo,
    })
}

/// Asks the AI what to change. Nothing is saved.
#[tauri::command]
#[specta::specta]
pub async fn propose_doc_edit(
    state: State<'_, AppState>,
    id: String,
    instruction: String,
) -> CmdResult<DocProposal> {
    let p = services::provider(&state.db, &state.vault)
        .await?
        .ok_or_else(no_ai)?;
    let doc = state.db.doc(&id).await?;
    let proposal =
        ps_agent::docs::propose_edit(p.as_ref(), &doc.data, &instruction, &today()).await?;
    let totals = proposal.applied.data.totals()?;
    Ok(DocProposal {
        proposal,
        totals,
        base_version: doc.summary.version,
    })
}

/// Saves an edit the user applied. Returns the new version.
#[tauri::command]
#[specta::specta]
pub async fn apply_doc_edit(
    state: State<'_, AppState>,
    id: String,
    data: ps_core::DocData,
    base_version: f64,
    change: String,
) -> CmdResult<f64> {
    let change = change.trim();
    let change = if change.is_empty() { "Edited" } else { change };
    let v = state
        .db
        .update_document(&id, &data, base_version as i64, change)
        .await?;
    Ok(v as f64)
}

#[tauri::command]
#[specta::specta]
pub async fn undo_doc(state: State<'_, AppState>, id: String) -> CmdResult<f64> {
    Ok(state.db.undo_document(&id).await? as f64)
}

#[tauri::command]
#[specta::specta]
pub async fn set_doc_sample(
    state: State<'_, AppState>,
    id: String,
    is_sample: bool,
) -> CmdResult<()> {
    Ok(state.db.set_document_sample(&id, is_sample).await?)
}

/// A new document from a sample or another document.
#[tauri::command]
#[specta::specta]
pub async fn copy_doc(state: State<'_, AppState>, id: String) -> CmdResult<String> {
    Ok(state.db.copy_document(&id).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_doc(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.db.delete_document(&id).await?)
}

/// Sets the logo from a PNG or JPEG file the user picked, or removes it.
#[tauri::command]
#[specta::specta]
pub async fn set_doc_logo(
    state: State<'_, AppState>,
    id: String,
    path: Option<String>,
) -> CmdResult<()> {
    let logo = match path {
        Some(p) => Some(
            tauri::async_runtime::spawn_blocking(move || read_logo(&p))
                .await
                .map_err(blocking_err)??,
        ),
        None => None,
    };
    Ok(state.db.set_document_logo(&id, logo).await?)
}

/// Writes the PDF to the path the user picked in the save dialog.
#[tauri::command]
#[specta::specta]
pub async fn save_doc_pdf(state: State<'_, AppState>, id: String, path: String) -> CmdResult<()> {
    if !path.to_ascii_lowercase().ends_with(".pdf") {
        return Err(ps_core::Error::Invalid("save the file with a .pdf name".into()).into());
    }
    let doc = state.db.doc(&id).await?;
    let logo = state.db.document_logo(&id).await?;
    tauri::async_runtime::spawn_blocking(move || -> ps_core::Result<()> {
        let out = ps_docs::render(
            &doc.data,
            logo.as_ref().map(|l| (l.bytes.as_slice(), l.mime.as_str())),
            ps_docs::Output::Pdf,
        )?;
        let ps_docs::Rendered::Pdf(bytes) = out else {
            unreachable!("asked for a PDF")
        };
        std::fs::write(&path, bytes)?;
        Ok(())
    })
    .await
    .map_err(blocking_err)??;
    Ok(())
}
