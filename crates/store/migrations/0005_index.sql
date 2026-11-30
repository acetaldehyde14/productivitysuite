-- Phase 2: folder indexing and hybrid search. Files are reached by id.

CREATE TABLE index_roots (
    id            TEXT PRIMARY KEY,
    path          TEXT NOT NULL UNIQUE,
    created_at    INTEGER NOT NULL,
    last_scan_at  INTEGER,
    last_error    TEXT
);

CREATE TABLE documents (
    id           TEXT PRIMARY KEY,
    root_id      TEXT NOT NULL REFERENCES index_roots (id) ON DELETE CASCADE,
    rel_path     TEXT NOT NULL,          -- inside the root, with / separators
    name         TEXT NOT NULL,
    ext          TEXT NOT NULL,
    size         INTEGER NOT NULL,
    modified_at  INTEGER NOT NULL,
    hash         TEXT NOT NULL,          -- blake3 of the file bytes
    status       TEXT NOT NULL CHECK (status IN ('indexed', 'empty', 'error')),
    error        TEXT,
    chunk_count  INTEGER NOT NULL DEFAULT 0,
    indexed_at   INTEGER NOT NULL,
    UNIQUE (root_id, rel_path)
);

CREATE TABLE chunks (
    id           INTEGER PRIMARY KEY,
    document_id  TEXT NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    position     INTEGER NOT NULL,
    page         INTEGER,
    text         TEXT NOT NULL,
    model        TEXT NOT NULL,          -- embedding model that made the vector
    embedding    BLOB NOT NULL           -- little endian f32 values
);
CREATE INDEX chunks_document ON chunks (document_id, position);

CREATE VIRTUAL TABLE chunks_fts USING fts5 (
    text, content = 'chunks', content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER chunks_fts_ai AFTER INSERT ON chunks BEGIN
    INSERT INTO chunks_fts (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER chunks_fts_ad AFTER DELETE ON chunks BEGIN
    INSERT INTO chunks_fts (chunks_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;
CREATE TRIGGER chunks_fts_au AFTER UPDATE ON chunks BEGIN
    INSERT INTO chunks_fts (chunks_fts, rowid, text) VALUES ('delete', old.id, old.text);
    INSERT INTO chunks_fts (rowid, text) VALUES (new.id, new.text);
END;
