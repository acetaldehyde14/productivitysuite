//! Background wiring: job handlers, inbox watchers and timers.
//!
//! Three workers share the job queue. The mail worker syncs; the AI worker
//! sorts mail and builds digests; the index worker reads files in the
//! folders the user picked. A slow model or a big folder therefore never
//! delays new mail showing up.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ps_agent::{digest, triage};
use ps_core::{IgnoreRules, MailAccount, Result};
use ps_llm::Provider;
use ps_store::{Db, Job, JobQueue, Worker};
use ps_vault::Vault;
use serde_json::json;
use tauri::{AppHandle, Emitter};
use tokio::sync::watch;

pub const SYNC: &str = "mail.sync";
pub const TRIAGE: &str = "ai.triage_pending";
pub const DIGEST: &str = "digest.build";
pub const PING: &str = "system.ping";
pub const INDEX: &str = "index.scan";

/// Timed sync for every account, also covering servers without IDLE.
const SYNC_EVERY: Duration = Duration::from_secs(10 * 60);
/// Messages sorted per triage job before it hands the AI worker back.
const TRIAGE_BATCH: u32 = 25;

/// Event the UI listens to. The payload names what changed.
pub const CHANGED: &str = "data-changed";

pub fn emit(app: &AppHandle, what: &str) {
    if let Err(e) = app.emit(CHANGED, what) {
        tracing::debug!(error = %e, "could not notify the UI");
    }
}

#[derive(Clone)]
pub struct Ctx {
    pub app: AppHandle,
    pub db: Db,
    pub jobs: JobQueue,
    pub vault: Arc<dyn Vault>,
    pub mail_dir: std::path::PathBuf,
    /// Turns text into vectors for search. Runs on this laptop.
    pub embedder: Arc<dyn ps_index::Embedder>,
}

/// Builds the AI provider from saved settings and the keychain. `None`
/// means AI is off.
pub async fn provider(db: &Db, vault: &Arc<dyn Vault>) -> Result<Option<Box<dyn Provider>>> {
    let settings = db.settings().await?;
    let key = match settings.ai.provider.secret_name() {
        Some(name) => {
            let v = vault.clone();
            let name = name.to_string();
            tokio::task::spawn_blocking(move || v.get(&name))
                .await
                .map_err(|e| ps_core::Error::Vault(format!("keychain task failed: {e}")))??
        }
        None => None,
    };
    ps_llm::from_settings(&settings.ai, settings.local_only, key)
}

fn account_id(job: &Job) -> std::result::Result<String, String> {
    job.payload["accountId"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "job has no accountId".to_string())
}

async fn run_sync(ctx: Ctx, job: Job) -> std::result::Result<(), String> {
    let id = account_id(&job)?;
    let account = match ctx.db.account(&id).await {
        Ok(a) => a,
        // Deleted since the job was queued.
        Err(ps_core::Error::NotFound(_)) => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let password = ps_mail::load_password(ctx.vault.clone(), &account)
        .await
        .map_err(|e| e.to_string())?;
    let report = ps_mail::sync::sync_account(&ctx.db, &ctx.mail_dir, &account, &password)
        .await
        .map_err(|e| e.to_string())?;
    tracing::info!(account = %account.address, new = report.new_ids.len(), more = report.more, "mail synced");
    if report.more {
        ctx.jobs
            .enqueue_unique(SYNC, json!({ "accountId": id }))
            .await
            .map_err(|e| e.to_string())?;
    }
    if !report.new_ids.is_empty() {
        // Rules need no AI, so routine mail is filed away even when no
        // provider is set up.
        apply_rules(&ctx).await?;
        ctx.jobs
            .enqueue_unique(TRIAGE, json!({}))
            .await
            .map_err(|e| e.to_string())?;
    }
    emit(&ctx.app, "mail");
    Ok(())
}

/// Most untriaged messages one rules pass looks at.
const RULES_BATCH: u32 = 2_000;

/// Files away untriaged mail that matches an ignore rule. Returns how many.
pub async fn apply_rules(ctx: &Ctx) -> std::result::Result<u32, String> {
    let settings = ctx.db.settings().await.map_err(|e| e.to_string())?;
    let rules = IgnoreRules::new(&settings.mail.ignore_rules).map_err(|e| e.to_string())?;
    let filed = ctx
        .db
        .apply_ignore_rules(&rules, RULES_BATCH)
        .await
        .map_err(|e| e.to_string())?;
    if filed > 0 {
        tracing::info!(filed, "filed mail away by rule");
    }
    Ok(filed)
}

async fn run_triage(ctx: Ctx) -> std::result::Result<(), String> {
    // Rules first, so ignored mail never reaches the model.
    if apply_rules(&ctx).await? > 0 {
        emit(&ctx.app, "mail");
    }
    let Some(p) = provider(&ctx.db, &ctx.vault)
        .await
        .map_err(|e| e.to_string())?
    else {
        // AI is off. Saving AI settings queues this job again.
        return Ok(());
    };
    let business = ctx
        .db
        .settings()
        .await
        .map_err(|e| e.to_string())?
        .business_name;
    let run = triage::triage_pending(&ctx.db, p.as_ref(), &business, TRIAGE_BATCH)
        .await
        .map_err(|e| e.to_string())?;
    if run.sorted + run.fallbacks > 0 {
        emit(&ctx.app, "mail");
    }
    // A full batch means there may be more.
    if run.sorted + run.fallbacks >= TRIAGE_BATCH {
        ctx.jobs
            .enqueue_unique(TRIAGE, json!({}))
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn run_digest(ctx: Ctx, job: Job) -> std::result::Result<(), String> {
    let p = match provider(&ctx.db, &ctx.vault).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, "AI not available for the digest overview");
            None
        }
    };
    digest::build_digest(&ctx.db, p.as_deref(), ps_store::now_ms())
        .await
        .map_err(|e| e.to_string())?;
    emit(&ctx.app, "digest");
    if job.payload["scheduled"].as_bool() == Some(true) {
        schedule_digest(&ctx.db, &ctx.jobs)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Replaces any waiting scheduled digest with one at the next run hour.
pub async fn schedule_digest(db: &Db, jobs: &JobQueue) -> Result<()> {
    let hour = db.settings().await?.digest_hour;
    let at = digest::next_run(&chrono::Local::now(), hour).timestamp_millis();
    jobs.cancel_queued(DIGEST).await?;
    jobs.enqueue_at(DIGEST, json!({ "scheduled": true }), at)
        .await?;
    Ok(())
}

pub fn mail_worker(ctx: &Ctx) -> Worker {
    let c = ctx.clone();
    Worker::new(ctx.jobs.clone())
        .on(SYNC, move |job| run_sync(c.clone(), job))
        .on(PING, |job| async move {
            tracing::info!(id = %job.id, "ping job ran");
            Ok(())
        })
        .exclusive()
}

async fn run_index(ctx: Ctx, job: Job) -> std::result::Result<(), String> {
    let root_id = job.payload["rootId"]
        .as_str()
        .ok_or_else(|| "job has no rootId".to_string())?;
    let root = match ctx.db.index_root(root_id).await {
        Ok(r) => r,
        // Removed since the job was queued.
        Err(ps_core::Error::NotFound(_)) => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let result = ps_index::scan_root(&ctx.db, &root, ctx.embedder.clone()).await;
    emit(&ctx.app, "index");
    match result {
        Ok(r) => {
            tracing::info!(folder = %root.path, added = r.added, updated = r.updated, removed = r.removed, failed = r.failed, "folder indexed");
            Ok(())
        }
        // A missing folder is shown on the Files page. Retrying will not help
        // until the user plugs the drive back in, and the timer rescans.
        Err(ps_core::Error::NotFound(_)) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Queues a scan of every indexed folder.
pub async fn index_all(db: &Db, jobs: &JobQueue) -> Result<usize> {
    let roots = db.index_roots().await?;
    for r in &roots {
        jobs.enqueue_unique(INDEX, json!({ "rootId": r.id }))
            .await?;
    }
    Ok(roots.len())
}

pub fn index_worker(ctx: &Ctx) -> Worker {
    let c = ctx.clone();
    Worker::new(ctx.jobs.clone())
        .on(INDEX, move |job| run_index(c.clone(), job))
        .exclusive()
}

pub fn ai_worker(ctx: &Ctx) -> Worker {
    let c1 = ctx.clone();
    let c2 = ctx.clone();
    Worker::new(ctx.jobs.clone())
        .on(TRIAGE, move |_job| run_triage(c1.clone()))
        .on(DIGEST, move |job| run_digest(c2.clone(), job))
        .exclusive()
}

/// One IDLE connection per account.
#[derive(Default)]
pub struct Watchers {
    running: Mutex<HashMap<String, watch::Sender<bool>>>,
}

impl Watchers {
    /// Starts watching an account's inbox, replacing any earlier watcher.
    pub fn start(&self, ctx: &Ctx, account: MailAccount) {
        self.stop(&account.id);
        let (tx, rx) = watch::channel(false);
        self.running.lock().unwrap().insert(account.id.clone(), tx);
        let jobs = ctx.jobs.clone();
        let id = account.id.clone();
        let vault = ctx.vault.clone();
        tauri::async_runtime::spawn(async move {
            let on_change = move || {
                let jobs = jobs.clone();
                let id = id.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = jobs.enqueue_unique(SYNC, json!({ "accountId": id })).await {
                        tracing::warn!(error = %e, "could not queue a sync");
                    }
                });
            };
            ps_mail::watch::watch_inbox(account, vault, on_change, rx).await;
        });
    }

    pub fn stop(&self, account_id: &str) {
        if let Some(tx) = self.running.lock().unwrap().remove(account_id) {
            let _ = tx.send(true);
        }
    }

    pub fn stop_all(&self) {
        for (_, tx) in self.running.lock().unwrap().drain() {
            let _ = tx.send(true);
        }
    }
}

/// Queues a sync for every account.
pub async fn sync_all(db: &Db, jobs: &JobQueue) -> Result<usize> {
    let accounts = db.accounts().await?;
    for a in &accounts {
        jobs.enqueue_unique(SYNC, json!({ "accountId": a.id }))
            .await?;
    }
    Ok(accounts.len())
}

/// Everything that runs on its own after start up.
pub fn start_background(ctx: Ctx, watchers: Arc<Watchers>, mut shutdown: watch::Receiver<bool>) {
    tauri::async_runtime::spawn(async move {
        // Start watchers and make sure a digest is scheduled.
        match ctx.db.accounts().await {
            Ok(accounts) => {
                for a in accounts {
                    watchers.start(&ctx, a);
                }
            }
            Err(e) => tracing::error!(error = %e, "could not load mail accounts"),
        }
        if let Err(e) = startup_digest(&ctx).await {
            tracing::warn!(error = %e, "could not schedule the digest");
        }
        if let Err(e) = ctx.jobs.enqueue_unique(TRIAGE, json!({})).await {
            tracing::warn!(error = %e, "could not queue triage");
        }
        if let Err(e) = index_all(&ctx.db, &ctx.jobs).await {
            tracing::warn!(error = %e, "could not queue folder scans");
        }

        let mut tick = tokio::time::interval(SYNC_EVERY);
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if let Err(e) = sync_all(&ctx.db, &ctx.jobs).await {
                        tracing::warn!(error = %e, "timed sync failed to queue");
                    }
                    if let Err(e) = index_all(&ctx.db, &ctx.jobs).await {
                        tracing::warn!(error = %e, "timed folder scan failed to queue");
                    }
                    let week_ago = ps_store::now_ms() - 7 * 24 * 3600 * 1000;
                    if let Err(e) = ctx.jobs.prune_finished(week_ago).await {
                        tracing::warn!(error = %e, "could not prune old jobs");
                    }
                }
                r = shutdown.changed() => {
                    if r.is_err() || *shutdown.borrow() {
                        watchers.stop_all();
                        return;
                    }
                }
            }
        }
    });
}

/// Schedules the next digest, and builds one now if today's is missing.
async fn startup_digest(ctx: &Ctx) -> Result<()> {
    schedule_digest(&ctx.db, &ctx.jobs).await?;
    let hour = ctx.db.settings().await?.digest_hour;
    let stale = match ctx.db.latest_digest().await? {
        Some(d) => digest::is_stale(d.created_at, &chrono::Local::now(), hour),
        None => true,
    };
    if stale && !ctx.db.accounts().await?.is_empty() {
        // Give the first sync a head start.
        let at = ps_store::now_ms() + 2 * 60 * 1000;
        ctx.jobs
            .enqueue_at(DIGEST, json!({ "scheduled": false }), at)
            .await?;
    }
    Ok(())
}
