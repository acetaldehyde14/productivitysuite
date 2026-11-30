-- Incoming mail over IMAP or POP3, unencrypted connections as a last
-- resort, and a separate SMTP login. SQLite cannot change a CHECK
-- constraint in place, so mail_accounts is rebuilt. Db::migrate runs
-- migrations with foreign keys off, so dropping the old table does not
-- cascade into messages, and checks the keys afterwards.

CREATE TABLE mail_accounts_new (
    id                 TEXT PRIMARY KEY,
    address            TEXT NOT NULL UNIQUE,
    display_name       TEXT NOT NULL,
    username           TEXT NOT NULL,
    incoming_protocol  TEXT NOT NULL CHECK (incoming_protocol IN ('imap', 'pop3')),
    incoming_host      TEXT NOT NULL,
    incoming_port      INTEGER NOT NULL,
    incoming_security  TEXT NOT NULL CHECK (incoming_security IN ('tls', 'starttls', 'none')),
    smtp_host          TEXT NOT NULL,
    smtp_port          INTEGER NOT NULL,
    smtp_security      TEXT NOT NULL CHECK (smtp_security IN ('tls', 'starttls', 'none')),
    smtp_username      TEXT NOT NULL DEFAULT '',   -- empty: same login as incoming
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL
);

INSERT INTO mail_accounts_new (id, address, display_name, username, incoming_protocol,
    incoming_host, incoming_port, incoming_security, smtp_host, smtp_port, smtp_security,
    smtp_username, created_at, updated_at)
SELECT id, address, display_name, username, 'imap', imap_host, imap_port, imap_security,
    smtp_host, smtp_port, smtp_security, '', created_at, updated_at
FROM mail_accounts;

DROP TABLE mail_accounts;
ALTER TABLE mail_accounts_new RENAME TO mail_accounts;

-- POP3 names each message with a UIDL string instead of a numbered UID.
-- Sync gives each one a local number, stored in messages.uid. A NULL
-- local_uid marks mail the first sync skipped because it was too old.
CREATE TABLE pop3_uidls (
    account_id  TEXT NOT NULL REFERENCES mail_accounts (id) ON DELETE CASCADE,
    uidl        TEXT NOT NULL,
    local_uid   INTEGER,
    seen_at     INTEGER NOT NULL,
    PRIMARY KEY (account_id, uidl)
);
