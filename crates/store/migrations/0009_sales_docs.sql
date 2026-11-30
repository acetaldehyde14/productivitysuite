-- Quotes and invoices as editable data. data_json holds a DocData. Every
-- change keeps the version it replaced, so an edit can be undone.
CREATE TABLE sales_docs (
    id           TEXT PRIMARY KEY,
    kind         TEXT NOT NULL CHECK (kind IN ('quote', 'invoice')),
    title        TEXT NOT NULL,
    is_sample    INTEGER NOT NULL DEFAULT 0,  -- a starting point for new ones
    data_json    TEXT NOT NULL,
    version      INTEGER NOT NULL DEFAULT 1,
    logo         BLOB,                         -- PNG or JPEG
    logo_mime    TEXT,
    source_name  TEXT NOT NULL DEFAULT '',     -- file it was read from
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);

CREATE INDEX sales_docs_by_update ON sales_docs (updated_at DESC);

CREATE TABLE sales_doc_versions (
    document_id  TEXT NOT NULL REFERENCES sales_docs (id) ON DELETE CASCADE,
    version      INTEGER NOT NULL,
    data_json    TEXT NOT NULL,
    change       TEXT NOT NULL,                -- the instruction, or what happened
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (document_id, version)
);
