-- AI reply drafts and the questions the app asks the user when it cannot
-- find an answer in their own data.

-- One row per drafted reply. The AI only ever creates rows with status
-- 'draft'. Approval stores a hash of the exact content; the send path
-- checks it again, and any edit clears it.
CREATE TABLE reply_drafts (
    id             TEXT PRIMARY KEY,
    message_id     TEXT NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    account_id     TEXT NOT NULL REFERENCES mail_accounts (id) ON DELETE CASCADE,
    to_json        TEXT NOT NULL,          -- JSON array of {name, addr}
    cc_json        TEXT NOT NULL,
    subject        TEXT NOT NULL,
    body           TEXT NOT NULL,
    status         TEXT NOT NULL CHECK (status IN ('draft', 'approved', 'sending', 'sent', 'discarded')),
    lookups_json   TEXT NOT NULL,          -- what the app looked up while drafting
    model          TEXT,
    approved_hash  TEXT,                   -- sha256 of the approved content
    approved_at    INTEGER,
    sent_at        INTEGER,
    last_error     TEXT,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
);
CREATE INDEX reply_drafts_message ON reply_drafts (message_id, created_at DESC);
CREATE INDEX reply_drafts_status ON reply_drafts (status, updated_at DESC);

-- Questions for the user. A lookup that finds nothing asks one, and the
-- answer is used by later drafts and lookups on the same topic.
CREATE TABLE questions (
    id           TEXT PRIMARY KEY,
    message_id   TEXT REFERENCES messages (id) ON DELETE SET NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('price', 'info')),
    topic        TEXT NOT NULL,            -- normalized, for matching
    item         TEXT NOT NULL,            -- as the sender wrote it
    question     TEXT NOT NULL,
    hints_json   TEXT NOT NULL,            -- file passages that may help
    answer       TEXT,
    status       TEXT NOT NULL CHECK (status IN ('open', 'answered', 'dismissed')),
    created_at   INTEGER NOT NULL,
    answered_at  INTEGER
);
CREATE INDEX questions_status ON questions (status, created_at DESC);
CREATE INDEX questions_topic ON questions (kind, topic);
