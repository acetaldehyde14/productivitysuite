-- Phase 1: mail accounts, synced messages, AI triage and the daily digest.
-- Times are Unix milliseconds in UTC.

CREATE TABLE mail_accounts (
    id             TEXT PRIMARY KEY,
    address        TEXT NOT NULL UNIQUE,
    display_name   TEXT NOT NULL,
    username       TEXT NOT NULL,
    imap_host      TEXT NOT NULL,
    imap_port      INTEGER NOT NULL,
    imap_security  TEXT NOT NULL CHECK (imap_security IN ('tls', 'starttls')),
    smtp_host      TEXT NOT NULL,
    smtp_port      INTEGER NOT NULL,
    smtp_security  TEXT NOT NULL CHECK (smtp_security IN ('tls', 'starttls')),
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
);

-- Where sync got to in each folder. A UIDVALIDITY change means the server
-- renumbered the folder, so sync starts over for it.
CREATE TABLE mail_folders (
    account_id    TEXT NOT NULL REFERENCES mail_accounts (id) ON DELETE CASCADE,
    name          TEXT NOT NULL,
    uidvalidity   INTEGER NOT NULL,
    last_uid      INTEGER NOT NULL,
    last_sync_at  INTEGER NOT NULL,
    last_error    TEXT,
    PRIMARY KEY (account_id, name)
);

CREATE TABLE messages (
    id               TEXT PRIMARY KEY,
    account_id       TEXT NOT NULL REFERENCES mail_accounts (id) ON DELETE CASCADE,
    folder           TEXT NOT NULL,
    uidvalidity      INTEGER NOT NULL,
    uid              INTEGER NOT NULL,
    message_id       TEXT,                 -- the Message-ID header
    in_reply_to      TEXT,
    from_name        TEXT NOT NULL,
    from_addr        TEXT NOT NULL,
    to_json          TEXT NOT NULL,        -- JSON array of {name, addr}
    cc_json          TEXT NOT NULL,
    subject          TEXT NOT NULL,
    sent_at          INTEGER,              -- the Date header
    received_at      INTEGER NOT NULL,     -- when sync stored it
    snippet          TEXT NOT NULL,
    body_text        TEXT NOT NULL,
    body_html        TEXT,                 -- already sanitized
    attachments_json TEXT NOT NULL,        -- JSON array of {name, mime, size}
    raw_sha256       TEXT NOT NULL,        -- raw .eml file in the mail folder
    seen             INTEGER NOT NULL DEFAULT 0,
    answered         INTEGER NOT NULL DEFAULT 0,
    flagged          INTEGER NOT NULL DEFAULT 0,
    handled_at       INTEGER,              -- user marked it done in the app
    UNIQUE (account_id, folder, uidvalidity, uid)
);

CREATE INDEX messages_by_date ON messages (account_id, folder, sent_at DESC);

-- One AI verdict per message. Rows here are suggestions, never actions.
CREATE TABLE triage (
    message_id   TEXT PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
    category     TEXT NOT NULL,
    priority     INTEGER NOT NULL CHECK (priority BETWEEN 1 AND 3),  -- 1 high, 3 low
    needs_reply  INTEGER NOT NULL,
    summary      TEXT NOT NULL,
    model        TEXT NOT NULL,
    created_at   INTEGER NOT NULL
);

CREATE INDEX triage_needs_reply ON triage (needs_reply, priority);

CREATE TABLE digests (
    id          TEXT PRIMARY KEY,
    created_at  INTEGER NOT NULL,
    overview    TEXT NOT NULL,             -- short AI written paragraph, may be empty
    items_json  TEXT NOT NULL,             -- ranked message ids with reasons
    model       TEXT
);
