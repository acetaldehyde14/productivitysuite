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
    #[specta(type = String)]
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
        let id = Uuid::now_v7().to_string();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO jobs (id, kind, payload, status, run_after, created_at, updated_at)
             VALUES (?, ?, ?, 'queued', ?, ?, ?)",
        )
        .bind(&id)
        .bind(kind)
        .bind(payload.to_string())
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(self.db.pool())
        .await
        .map_err(db_err)?;
        self.wake.notify_one();
        Ok(id)
    }

    /// Takes the oldest ready job and marks it running.
    pub async fn claim_next(&self) -> Result<Option<Job>> {
        let now = now_ms();
        let row: Option<JobRow> = sqlx::query_as(
            "UPDATE jobs SET status = 'running', attempts = attempts + 1, updated_at = ?
             WHERE id = (
                 SELECT id FROM jobs WHERE status = 'queued' AND run_after <= ?
                 ORDER BY run_after, id LIMIT 1
             )
             RETURNING id, kind, payload, status, attempts, max_attempts, run_after, last_error, created_at",
        )
        .bind(now)
        .bind(now)
        .fetch_optional(self.db.pool())
        .await
        .map_err(db_err)?;
        row.map(Job::try_from).transpose()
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

    /// Puts jobs left in `running` by a crash or forced quit back in the queue.
    pub async fn recover_interrupted(&self) -> Result<u64> {
        let res = sqlx::query(
            "UPDATE jobs SET status = 'queued', updated_at = ? WHERE status = 'running'",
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
}

impl Worker {
    pub fn new(queue: JobQueue) -> Self {
        Self {
            queue,
            handlers: HashMap::new(),
            idle_poll: Duration::from_secs(5),
        }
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

    /// Runs every ready job once. Returns how many ran. Useful in tests.
    pub async fn drain(&self) -> Result<usize> {
        let mut n = 0;
        while let Some(job) = self.queue.claim_next().await? {
            self.run_one(job).await?;
            n += 1;
        }
        Ok(n)
    }

    /// Loops until `shutdown` flips to true. Wakes on new jobs, and polls
    /// every few seconds for retries whose delay has passed.
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) -> Result<()> {
        let recovered = self.queue.recover_interrupted().await?;
        if recovered > 0 {
            tracing::info!(recovered, "requeued jobs interrupted by the last shutdown");
        }
        loop {
            if *shutdown.borrow() {
                return Ok(());
            }
            if self.drain().await? == 0 {
                tokio::select! {
                    _ = self.queue.wake.notified() => {}
                    _ = tokio::time::sleep(self.idle_poll) => {}
                    _ = shutdown.changed() => {}
                }
            }
        }
    }

    async fn run_one(&self, job: Job) -> Result<()> {
        let Some(handler) = self.handlers.get(&job.kind).cloned() else {
            tracing::warn!(kind = %job.kind, id = %job.id, "no handler for job kind");
            return self
                .queue
                .fail(&job, "no handler registered for this job kind")
                .await;
        };
        let span =
            tracing::info_span!("job", kind = %job.kind, id = %job.id, attempt = job.attempts);
        let _guard = span.enter();
        // Run the handler on its own task, so a panic fails this job instead of the worker.
        let result = tokio::spawn(handler(job.clone())).await;
        match result {
            Ok(Ok(())) => self.queue.complete(&job.id).await,
            Ok(Err(msg)) => {
                tracing::warn!(error = %msg, "job failed");
                self.queue.fail(&job, &msg).await
            }
            Err(join_err) => {
                tracing::error!(error = %join_err, "job panicked");
                self.queue.fail(&job, "job panicked").await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn queue() -> JobQueue {
        JobQueue::new(Db::open_in_memory().await.unwrap())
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
