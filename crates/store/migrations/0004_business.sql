-- Phase 2: customers, products, stock, price tiers and rules, and saved
-- spreadsheet mappings. Money is integer cents. Times are Unix ms in UTC.

CREATE TABLE price_tiers (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at  INTEGER NOT NULL
);

CREATE TABLE customers (
    id                  TEXT PRIMARY KEY,
    code                TEXT,                  -- the company's own code, optional
    name                TEXT NOT NULL,
    company             TEXT NOT NULL DEFAULT '',
    email               TEXT NOT NULL DEFAULT '',
    phone               TEXT NOT NULL DEFAULT '',
    domains             TEXT NOT NULL DEFAULT '[]',   -- JSON array of mail domains
    billing_address     TEXT NOT NULL DEFAULT '',
    tax_id              TEXT NOT NULL DEFAULT '',
    payment_terms_days  INTEGER NOT NULL DEFAULT 30,
    price_tier_id       TEXT REFERENCES price_tiers (id) ON DELETE SET NULL,
    notes               TEXT NOT NULL DEFAULT '',
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL,
    deleted_at          INTEGER
);

CREATE UNIQUE INDEX customers_code ON customers (code COLLATE NOCASE)
    WHERE code IS NOT NULL AND deleted_at IS NULL;
CREATE INDEX customers_email ON customers (email) WHERE deleted_at IS NULL;

-- One row per (customer, domain), so mail can be matched by domain fast.
CREATE TABLE customer_domains (
    customer_id  TEXT NOT NULL REFERENCES customers (id) ON DELETE CASCADE,
    domain       TEXT NOT NULL,
    PRIMARY KEY (customer_id, domain)
);
CREATE INDEX customer_domains_domain ON customer_domains (domain);

CREATE TABLE products (
    id              TEXT PRIMARY KEY,
    sku             TEXT NOT NULL,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    unit            TEXT NOT NULL DEFAULT 'pc',
    price_cents     INTEGER NOT NULL DEFAULT 0 CHECK (price_cents >= 0),
    category        TEXT NOT NULL DEFAULT '',
    lead_time_days  INTEGER NOT NULL DEFAULT 0,
    active          INTEGER NOT NULL DEFAULT 1,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    deleted_at      INTEGER
);

CREATE UNIQUE INDEX products_sku ON products (sku COLLATE NOCASE) WHERE deleted_at IS NULL;

-- Keyword search over products, kept in step by triggers. It holds its
-- own copy of the text, keyed by product id, because the products table
-- has no stable integer rowid.
CREATE VIRTUAL TABLE products_fts USING fts5 (
    product_id UNINDEXED, sku, name, description, category,
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER products_fts_ai AFTER INSERT ON products BEGIN
    INSERT INTO products_fts (product_id, sku, name, description, category)
    VALUES (new.id, new.sku, new.name, new.description, new.category);
END;
CREATE TRIGGER products_fts_ad AFTER DELETE ON products BEGIN
    DELETE FROM products_fts WHERE product_id = old.id;
END;
CREATE TRIGGER products_fts_au AFTER UPDATE OF sku, name, description, category ON products BEGIN
    DELETE FROM products_fts WHERE product_id = old.id;
    INSERT INTO products_fts (product_id, sku, name, description, category)
    VALUES (new.id, new.sku, new.name, new.description, new.category);
END;

CREATE TABLE stock_levels (
    product_id  TEXT NOT NULL REFERENCES products (id) ON DELETE CASCADE,
    location    TEXT NOT NULL,
    on_hand     INTEGER NOT NULL DEFAULT 0,
    reserved    INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (product_id, location)
);

-- Every stock change, with why it happened. Append only.
CREATE TABLE stock_movements (
    id          TEXT PRIMARY KEY,
    product_id  TEXT NOT NULL REFERENCES products (id) ON DELETE CASCADE,
    location    TEXT NOT NULL,
    change      INTEGER NOT NULL,
    reason      TEXT NOT NULL,         -- 'import', 'adjust', later 'order'
    reference   TEXT,
    at          INTEGER NOT NULL
);
CREATE INDEX stock_movements_product ON stock_movements (product_id, at);

CREATE TABLE price_rules (
    id                TEXT PRIMARY KEY,
    tier_id           TEXT REFERENCES price_tiers (id) ON DELETE CASCADE,
    product_id        TEXT REFERENCES products (id) ON DELETE CASCADE,
    category          TEXT,
    min_qty           INTEGER NOT NULL DEFAULT 1 CHECK (min_qty >= 1),
    unit_price_cents  INTEGER CHECK (unit_price_cents >= 0),
    percent_off_bp    INTEGER CHECK (percent_off_bp BETWEEN 1 AND 10000),
    valid_from        INTEGER,
    valid_to          INTEGER,
    note              TEXT NOT NULL DEFAULT '',
    source            TEXT NOT NULL DEFAULT 'manual',   -- 'manual' or 'import'
    created_at        INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL,
    CHECK ((unit_price_cents IS NULL) != (percent_off_bp IS NULL))
);
CREATE INDEX price_rules_product ON price_rules (product_id);

-- A confirmed spreadsheet mapping, so a re import of the same layout
-- needs no AI call. The fingerprint covers the sheet name and headers.
CREATE TABLE import_mappings (
    fingerprint   TEXT PRIMARY KEY,
    file_name     TEXT NOT NULL,
    mapping_json  TEXT NOT NULL,
    updated_at    INTEGER NOT NULL
);
