-- Phase 0 schema. Later phases add mail, business and index tables in
-- their own migration files. Times are Unix milliseconds in UTC.

CREATE TABLE settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,          -- JSON
    updated_at  INTEGER NOT NULL
);

CREATE TABLE jobs (
    id            TEXT PRIMARY KEY,     -- UUID v7, sorts by creation time
    kind          TEXT NOT NULL,        -- e.g. 'mail.sync', 'ai.triage'
    payload       TEXT NOT NULL,        -- JSON
    status        TEXT NOT NULL CHECK (status IN ('queued', 'running', 'done', 'failed')),
    attempts      INTEGER NOT NULL DEFAULT 0,
    max_attempts  INTEGER NOT NULL DEFAULT 5,
    run_after     INTEGER NOT NULL,
    last_error    TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

CREATE INDEX jobs_ready ON jobs (status, run_after);

CREATE TABLE audit_log (
    id       TEXT PRIMARY KEY,
    at       INTEGER NOT NULL,
    actor    TEXT NOT NULL,             -- 'user', 'agent', 'system'
    action   TEXT NOT NULL,             -- e.g. 'settings.update', 'draft.approve'
    subject  TEXT,
    detail   TEXT                       -- JSON
);

CREATE INDEX audit_log_at ON audit_log (at);
