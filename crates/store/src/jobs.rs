//! A small durable job queue on top of SQLite.
//!
//! Mail sync, AI triage, indexing and other slow work run as jobs. A job
//! row survives restarts, failed jobs retry with backoff, and a job that
//! was running when the app closed goes back to the queue on next start.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use ps_core::Result;
use serde::Serialize;
use specta::Type;
use tokio::sync::{watch, Notify};
use tracing::Instrument;
use uuid::Uuid;

use crate::{db_err, now_ms, Db};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
}

impl JobStatus {
    fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "done" => Self::Done,
            "failed" => Self::Failed,
            _ => Self::Queued,
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub payload: serde_json::Value,
    pub status: JobStatus,
    pub attempts: u32,
    pub max_attempts: u32,
    #[specta(type = f64)]
    pub run_after: i64,
    pub last_error: Option<String>,
    #[specta(type = f64)]
    pub created_at: i64,
}

#[derive(sqlx::FromRow)]
struct JobRow {
    id: String,
    kind: String,
    payload: String,
    status: String,
    attempts: i64,
    max_attempts: i64,
    run_after: i64,
    last_error: Option<String>,
    created_at: i64,
}

impl TryFrom<JobRow> for Job {
    type Error = ps_core::Error;
    fn try_from(r: JobRow) -> Result<Self> {
        Ok(Job {
            id: r.id,
            kind: r.kind,
            payload: serde_json::from_str(&r.payload)?,
            status: JobStatus::parse(&r.status),
            attempts: r.attempts as u32,
            max_attempts: r.max_attempts as u32,
            run_after: r.run_after,
            last_error: r.last_error,
            created_at: r.created_at,
        })
    }
}

/// Retry delay after the given number of attempts: 5s, 10s, 20s, ... up to 1 hour.
pub(crate) fn backoff_ms(attempts: u32) -> i64 {
    let secs = 5u64.saturating_mul(1u64 << attempts.saturating_sub(1).min(20));
    (secs.min(3600) * 1000) as i64
}

/// Queue operations. Cheap to clone.
#[derive(Clone)]
pub struct JobQueue {
    db: Db,
    wake: Arc<Notify>,
}

impl JobQueue {
    pub fn new(db: Db) -> Self {
        Self {
            db,
            wake: Arc::new(Notify::new()),
        }
    }

    /// Adds a job that can run right away.
    pub async fn enqueue(&self, kind: &str, payload: serde_json::Value) -> Result<String> {
        self.enqueue_at(kind, payload, now_ms()).await
    }

    /// Adds a job that waits until `run_after` (Unix milliseconds).
    pub async fn enqueue_at(
        &self,
        kind: &str,
        payload: serde_json::Value,
        run_after: i64,
    ) -> Result<String> {
        let id = Uuid::now_v7().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO jobs (id, kind, payload, status, run_after, created_at, updated_at)
             VALUES (?, ?, ?, 'queued', ?, ?, ?)",
        )
        .bind(&id)
        .bind(kind)
        .bind(payload.to_string())
        .bind(run_after)
        .bind(now)
        .bind(now)
        .execute(self.db.pool())
        .await
        .map_err(db_err)?;
        self.wake_workers();
        Ok(id)
    }

    /// Adds a job unless one with the same kind and payload is already
    /// queued. Returns `None` when it skipped. Use it for work that a second
    /// copy would only repeat, such as syncing the same mailbox.
    pub async fn enqueue_unique(
        &self,
        kind: &str,
        payload: serde_json::Value,
    ) -> Result<Option<String>> {
        let id = Uuid::now_v7().to_string();
        let now = now_ms();
        let body = payload.to_string();
        let res = sqlx::query(
            "INSERT INTO jobs (id, kind, payload, status, run_after, created_at, updated_at)
             SELECT ?, ?, ?, 'queued', ?, ?, ?
             WHERE NOT EXISTS (
                 SELECT 1 FROM jobs WHERE kind = ? AND payload = ? AND status = 'queued'
             )",
        )
        .bind(&id)
        .bind(kind)
        .bind(&body)
        .bind(now)
        .bind(now)
        .bind(now)
        .bind(kind)
        .bind(&body)
        .execute(self.db.pool())
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 0 {
            return Ok(None);
        }
        self.wake_workers();
        Ok(Some(id))
    }

    /// True if a job of this kind is waiting to run.
    pub async fn has_queued(&self, kind: &str) -> Result<bool> {
        let (n,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM jobs WHERE kind = ? AND status = 'queued'")
                .bind(kind)
                .fetch_one(self.db.pool())
                .await
                .map_err(db_err)?;
        Ok(n > 0)
    }

    /// Deletes finished jobs older than `before_ms`, so the table stays small.
    pub async fn prune_finished(&self, before_ms: i64) -> Result<u64> {
        let res =
            sqlx::query("DELETE FROM jobs WHERE status IN ('done', 'failed') AND updated_at < ?")
                .bind(before_ms)
                .execute(self.db.pool())
                .await
                .map_err(db_err)?;
        Ok(res.rows_affected())
    }

    /// Takes the oldest ready job and marks it running.
    pub async fn claim_next(&self) -> Result<Option<Job>> {
        self.claim_next_of(None).await
    }

    /// Like [`JobQueue::claim_next`], limited to the given kinds when set.
    pub async fn claim_next_of(&self, kinds: Option<&[String]>) -> Result<Option<Job>> {
        let now = now_ms();
        let mut b: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
            "UPDATE jobs SET status = 'running', attempts = attempts + 1, updated_at = ",
        );
        b.push_bind(now);
        b.push(" WHERE id = (SELECT id FROM jobs WHERE status = 'queued' AND run_after <= ");
        b.push_bind(now);
        if let Some(kinds) = kinds {
            if kinds.is_empty() {
                return Ok(None);
            }
            b.push(" AND kind IN (");
            let mut sep = b.separated(", ");
            for k in kinds {
                sep.push_bind(k.clone());
            }
            b.push(")");
        }
        b.push(
            " ORDER BY run_after, id LIMIT 1)
             RETURNING id, kind, payload, status, attempts, max_attempts, run_after, last_error, created_at",
        );
        let row: Option<JobRow> = b
            .build_query_as()
            .fetch_optional(self.db.pool())
            .await
            .map_err(db_err)?;
        row.map(Job::try_from).transpose()
    }

    /// Removes queued jobs of one kind that have not started. Returns how many.
    pub async fn cancel_queued(&self, kind: &str) -> Result<u64> {
        let res = sqlx::query("DELETE FROM jobs WHERE kind = ? AND status = 'queued'")
            .bind(kind)
            .execute(self.db.pool())
            .await
            .map_err(db_err)?;
        Ok(res.rows_affected())
    }

    /// Wakes every worker that is waiting, and leaves a wake for one that is
    /// busy, so it checks again as soon as it is free.
    fn wake_workers(&self) {
        self.wake.notify_waiters();
        self.wake.notify_one();
    }

    pub async fn complete(&self, id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE jobs SET status = 'done', last_error = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(now_ms())
        .bind(id)
        .execute(self.db.pool())
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// Records a failure. The job retries later, or stays failed once it
    /// used all its attempts.
    pub async fn fail(&self, job: &Job, error: &str) -> Result<()> {
        let now = now_ms();
        let (status, run_after) = if job.attempts >= job.max_attempts {
            ("failed", job.run_after)
        } else {
            ("queued", now + backoff_ms(job.attempts))
        };
        sqlx::query(
            "UPDATE jobs SET status = ?, run_after = ?, last_error = ?, updated_at = ? WHERE id = ?",
        )
        .bind(status)
        .bind(run_after)
        .bind(error)
        .bind(now)
        .bind(&job.id)
        .execute(self.db.pool())
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// Handles jobs left in `running` by a crash or forced quit. An
    /// interrupted run counts as an attempt: jobs with attempts left go back
    /// in the queue, and jobs that were on their last attempt are marked failed.
    pub async fn recover_interrupted(&self) -> Result<u64> {
        let res = sqlx::query(
            "UPDATE jobs SET
                 status = CASE WHEN attempts >= max_attempts THEN 'failed' ELSE 'queued' END,
                 last_error = CASE WHEN attempts >= max_attempts
                                   THEN 'interrupted during its last attempt'
                                   ELSE last_error END,
                 updated_at = ?
             WHERE status = 'running'",
        )
        .bind(now_ms())
        .execute(self.db.pool())
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected())
    }

    /// Newest jobs first, for the UI.
    pub async fn recent(&self, limit: u32) -> Result<Vec<Job>> {
        let rows: Vec<JobRow> = sqlx::query_as(
            "SELECT id, kind, payload, status, attempts, max_attempts, run_after, last_error, created_at
             FROM jobs ORDER BY created_at DESC, id DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(self.db.pool())
        .await
        .map_err(db_err)?;
        rows.into_iter().map(Job::try_from).collect()
    }
}

type HandlerFuture = Pin<Box<dyn Future<Output = std::result::Result<(), String>> + Send>>;

/// Runs one kind of job. Return `Err` with a short message to retry later.
pub type JobHandler = Arc<dyn Fn(Job) -> HandlerFuture + Send + Sync>;

/// Pulls jobs off the queue and runs the handler registered for each kind.
pub struct Worker {
    queue: JobQueue,
    handlers: HashMap<String, JobHandler>,
    idle_poll: Duration,
    exclusive: bool,
}

impl Worker {
    pub fn new(queue: JobQueue) -> Self {
        Self {
            queue,
            handlers: HashMap::new(),
            idle_poll: Duration::from_secs(5),
            exclusive: false,
        }
    }

    /// Only claims jobs whose kind has a handler here. Lets two workers
    /// share one queue, so slow AI jobs never hold up mail sync. Jobs of a
    /// kind no exclusive worker handles stay queued.
    pub fn exclusive(mut self) -> Self {
        self.exclusive = true;
        self
    }

    /// Registers the handler for one job kind.
    pub fn on<F, Fut>(mut self, kind: &str, f: F) -> Self
    where
        F: Fn(Job) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), String>> + Send + 'static,
    {
        self.handlers
            .insert(kind.to_string(), Arc::new(move |job| Box::pin(f(job))));
        self
    }

    /// Runs ready jobs until none are left. Returns the number of attempts
    /// it made, not distinct jobs: if a job fails and its retry delay passes
    /// while other jobs run, the same drain can try it again.
    pub async fn drain(&self) -> Result<usize> {
        self.drain_until(|| false).await
    }

    /// Like [`Worker::drain`], but checks `stop` before claiming each job.
    /// A job already running always finishes and has its outcome recorded.
    async fn drain_until(&self, stop: impl Fn() -> bool) -> Result<usize> {
        let mut n = 0;
        while !stop() {
            let kinds: Option<Vec<String>> = self
                .exclusive
                .then(|| self.handlers.keys().cloned().collect());
            let Some(job) = self.queue.claim_next_of(kinds.as_deref()).await? else {
                break;
            };
            self.run_one(job).await?;
            n += 1;
        }
        Ok(n)
    }

    /// Loops until `shutdown` flips to true or its sender is dropped. Wakes
    /// on new jobs, and polls every few seconds for retries whose delay has
    /// passed. Database errors, such as a lock held too long, are logged and
    /// retried with a growing delay, so the worker never stops on its own.
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) -> Result<()> {
        let mut failures = 0u32;
        loop {
            match self.queue.recover_interrupted().await {
                Ok(n) => {
                    if n > 0 {
                        tracing::info!(
                            recovered = n,
                            "handled jobs interrupted by the last shutdown"
                        );
                    }
                    break;
                }
                Err(e) => {
                    failures += 1;
                    tracing::warn!(error = %e, "could not recover interrupted jobs, retrying");
                    tokio::time::sleep(error_delay(failures)).await;
                }
            }
        }

        failures = 0;
        loop {
            if *shutdown.borrow() {
                return Ok(());
            }
            let wait = match self.drain_until(|| *shutdown.borrow()).await {
                Ok(0) => {
                    failures = 0;
                    self.idle_poll
                }
                Ok(_) => {
                    failures = 0;
                    continue;
                }
                Err(e) => {
                    failures += 1;
                    tracing::warn!(error = %e, failures, "job worker hit a database error, retrying");
                    error_delay(failures)
                }
            };
            tokio::select! {
                _ = self.queue.wake.notified() => {}
                _ = tokio::time::sleep(wait) => {}
                changed = shutdown.changed() => {
                    if changed.is_err() {
                        // Sender dropped: the app is gone, so stop.
                        return Ok(());
                    }
                }
            }
        }
    }

    async fn run_one(&self, job: Job) -> Result<()> {
        let span =
            tracing::info_span!("job", kind = %job.kind, id = %job.id, attempt = job.attempts);
        let Some(handler) = self.handlers.get(&job.kind).cloned() else {
            span.in_scope(|| tracing::warn!("no handler for job kind"));
            return self
                .record(&job, Err("no handler registered for this job kind".into()))
                .instrument(span)
                .await;
        };

        // Call the handler inside the spawned task, so a panic while building
        // its future, or while running it, fails this job and not the worker.
        let task_job = job.clone();
        let result =
            tokio::spawn(async move { handler(task_job).await }.instrument(span.clone())).await;
        let outcome = match result {
            Ok(Ok(())) => Ok(()),
            Ok(Err(msg)) => {
                span.in_scope(|| tracing::warn!(error = %msg, "job failed"));
                Err(msg)
            }
            Err(join_err) => {
                span.in_scope(|| tracing::error!(error = %join_err, "job panicked"));
                Err("job panicked".to_string())
            }
        };
        self.record(&job, outcome).instrument(span).await
    }

    /// Saves a finished attempt's outcome. The handler already ran, so on a
    /// database error this keeps the outcome and retries the write, with a
    /// delay capped at 30s, until it succeeds. It never runs the handler again.
    async fn record(&self, job: &Job, outcome: std::result::Result<(), String>) -> Result<()> {
        let mut tries = 0u32;
        loop {
            let res = match &outcome {
                Ok(()) => self.queue.complete(&job.id).await,
                Err(msg) => self.queue.fail(job, msg).await,
            };
            match res {
                Ok(()) => return Ok(()),
                Err(e) => {
                    tries += 1;
                    tracing::warn!(error = %e, tries, "could not save job outcome, retrying");
                    tokio::time::sleep(error_delay(tries)).await;
                }
            }
        }
    }
}

/// Delay after repeated database errors: 1s, 2s, 4s, ... up to 30s.
fn error_delay(failures: u32) -> Duration {
    let secs = 1u64 << failures.saturating_sub(1).min(5);
    Duration::from_secs(secs.min(30))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn queue() -> JobQueue {
        JobQueue::new(Db::open_in_memory().await.unwrap())
    }

    #[tokio::test]
    async fn delayed_job_waits_until_due() {
        let q = queue().await;
        q.enqueue_at("later", serde_json::json!({}), now_ms() + 60_000)
            .await
            .unwrap();
        assert!(q.claim_next().await.unwrap().is_none());
        assert!(q.has_queued("later").await.unwrap());
        q.enqueue_at("now", serde_json::json!({}), now_ms() - 1)
            .await
            .unwrap();
        assert_eq!(q.claim_next().await.unwrap().unwrap().kind, "now");
    }

    #[tokio::test]
    async fn unique_enqueue_skips_while_queued() {
        let q = queue().await;
        let p = serde_json::json!({ "accountId": "a" });
        assert!(q
            .enqueue_unique("mail.sync", p.clone())
            .await
            .unwrap()
            .is_some());
        assert!(q
            .enqueue_unique("mail.sync", p.clone())
            .await
            .unwrap()
            .is_none());
        // A different payload is a different job.
        assert!(q
            .enqueue_unique("mail.sync", serde_json::json!({ "accountId": "b" }))
            .await
            .unwrap()
            .is_some());
        // Once the first one is running, a new one may queue behind it.
        q.claim_next().await.unwrap().unwrap();
        assert!(q.enqueue_unique("mail.sync", p).await.unwrap().is_some());
        assert!(!q.has_queued("other").await.unwrap());
    }

    #[tokio::test]
    async fn exclusive_workers_split_the_queue() {
        let q = queue().await;
        q.enqueue("ai.slow", serde_json::json!({})).await.unwrap();
        q.enqueue("mail.sync", serde_json::json!({})).await.unwrap();
        let mail = Worker::new(q.clone())
            .on("mail.sync", |_| async { Ok(()) })
            .exclusive();
        assert_eq!(mail.drain().await.unwrap(), 1);
        let left = q.recent(10).await.unwrap();
        let slow = left.iter().find(|j| j.kind == "ai.slow").unwrap();
        assert_eq!(slow.status, JobStatus::Queued);

        // A worker with no handlers claims nothing when exclusive.
        assert_eq!(Worker::new(q.clone()).exclusive().drain().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn cancel_queued_leaves_running_jobs() {
        let q = queue().await;
        q.enqueue("digest.build", serde_json::json!({}))
            .await
            .unwrap();
        q.claim_next().await.unwrap().unwrap();
        q.enqueue_at("digest.build", serde_json::json!({}), now_ms() + 1000)
            .await
            .unwrap();
        assert_eq!(q.cancel_queued("digest.build").await.unwrap(), 1);
        assert_eq!(q.recent(10).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn prune_keeps_open_jobs() {
        let q = queue().await;
        let done = q.enqueue("a", serde_json::json!({})).await.unwrap();
        q.claim_next().await.unwrap().unwrap();
        q.complete(&done).await.unwrap();
        q.enqueue("b", serde_json::json!({})).await.unwrap();
        assert_eq!(q.prune_finished(now_ms() + 1).await.unwrap(), 1);
        assert_eq!(q.recent(10).await.unwrap().len(), 1);
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff_ms(1), 5_000);
        assert_eq!(backoff_ms(2), 10_000);
        assert_eq!(backoff_ms(3), 20_000);
        assert_eq!(backoff_ms(30), 3_600_000);
    }

    #[tokio::test]
    async fn runs_a_job_to_done() {
        let q = queue().await;
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let worker = Worker::new(q.clone()).on("demo", move |_job| {
            let h = h.clone();
            async move {
                h.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        });
        q.enqueue("demo", serde_json::json!({"n": 1}))
            .await
            .unwrap();
        assert_eq!(worker.drain().await.unwrap(), 1);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let jobs = q.recent(10).await.unwrap();
        assert_eq!(jobs[0].status, JobStatus::Done);
        assert_eq!(jobs[0].payload["n"], 1);
    }

    #[tokio::test]
    async fn failure_schedules_retry_then_gives_up() {
        let q = queue().await;
        let worker = Worker::new(q.clone()).on("flaky", |_job| async { Err("boom".to_string()) });
        q.enqueue("flaky", serde_json::json!({})).await.unwrap();

        worker.drain().await.unwrap();
        let job = &q.recent(1).await.unwrap()[0];
        assert_eq!(job.status, JobStatus::Queued);
        assert_eq!(job.attempts, 1);
        assert_eq!(job.last_error.as_deref(), Some("boom"));
        assert!(job.run_after > now_ms(), "retry waits for the backoff");

        // Force the remaining attempts to be ready now.
        for _ in 1..job.max_attempts {
            sqlx::query("UPDATE jobs SET run_after = 0")
                .execute(q.db.pool())
                .await
                .unwrap();
            worker.drain().await.unwrap();
        }
        let job = &q.recent(1).await.unwrap()[0];
        assert_eq!(job.status, JobStatus::Failed);
        assert_eq!(job.attempts, job.max_attempts);
    }

    #[tokio::test]
    async fn panicking_handler_fails_the_job_not_the_worker() {
        let q = queue().await;
        let worker = Worker::new(q.clone()).on("bad", |_job| async { panic!("oops") });
        q.enqueue("bad", serde_json::json!({})).await.unwrap();
        worker.drain().await.unwrap();
        let job = &q.recent(1).await.unwrap()[0];
        assert_eq!(job.last_error.as_deref(), Some("job panicked"));
    }

    #[tokio::test]
    async fn panic_before_the_future_is_built_fails_the_job() {
        let q = queue().await;
        let worker = Worker::new(q.clone()).on(
            "bad-early",
            |_job| -> std::future::Ready<std::result::Result<(), String>> {
                panic!("panics before returning a future")
            },
        );
        q.enqueue("bad-early", serde_json::json!({})).await.unwrap();
        worker.drain().await.unwrap();
        let job = &q.recent(1).await.unwrap()[0];
        assert_eq!(job.status, JobStatus::Queued);
        assert_eq!(job.last_error.as_deref(), Some("job panicked"));
    }

    #[tokio::test]
    async fn interrupted_last_attempt_is_marked_failed() {
        let q = queue().await;
        q.enqueue("demo", serde_json::json!({})).await.unwrap();
        sqlx::query("UPDATE jobs SET attempts = max_attempts - 1")
            .execute(q.db.pool())
            .await
            .unwrap();
        let claimed = q.claim_next().await.unwrap().unwrap();
        assert_eq!(claimed.attempts, claimed.max_attempts);
        assert_eq!(q.recover_interrupted().await.unwrap(), 1);
        let job = &q.recent(1).await.unwrap()[0];
        assert_eq!(job.status, JobStatus::Failed);
        assert!(q.claim_next().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn run_stops_when_shutdown_sender_is_dropped() {
        let q = queue().await;
        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(Worker::new(q).run(rx));
        drop(tx);
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("worker should stop")
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn drain_until_stops_before_claiming_more() {
        let q = queue().await;
        let worker = Worker::new(q.clone()).on("demo", |_job| async { Ok(()) });
        q.enqueue("demo", serde_json::json!({})).await.unwrap();
        q.enqueue("demo", serde_json::json!({})).await.unwrap();
        let checks = AtomicUsize::new(0);
        let n = worker
            .drain_until(|| checks.fetch_add(1, Ordering::SeqCst) >= 1)
            .await
            .unwrap();
        assert_eq!(n, 1, "one job ran, then the stop check held the second");
    }

    #[tokio::test]
    async fn interrupted_jobs_go_back_to_the_queue() {
        let q = queue().await;
        q.enqueue("demo", serde_json::json!({})).await.unwrap();
        let claimed = q.claim_next().await.unwrap().unwrap();
        assert_eq!(claimed.status, JobStatus::Running);
        assert_eq!(q.recover_interrupted().await.unwrap(), 1);
        assert!(q.claim_next().await.unwrap().is_some());
    }

    #[tokio::test]
    async fn unknown_kind_is_recorded_as_error() {
        let q = queue().await;
        let worker = Worker::new(q.clone());
        q.enqueue("nobody.handles.this", serde_json::json!({}))
            .await
            .unwrap();
        worker.drain().await.unwrap();
        let job = &q.recent(1).await.unwrap()[0];
        assert!(job.last_error.as_deref().unwrap().contains("no handler"));
    }
}
