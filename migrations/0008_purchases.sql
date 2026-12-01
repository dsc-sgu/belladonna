CREATE TABLE purchases (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL CHECK (length(trim(title)) > 0),
    acquired_on TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor >= 0),
    currency_code TEXT CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    archived_at INTEGER
) STRICT;

CREATE INDEX purchases_history ON purchases(acquired_on DESC, id) WHERE archived_at IS NULL;

CREATE TABLE purchase_evidence (
    purchase_id TEXT NOT NULL REFERENCES purchases(id),
    receipt_id TEXT REFERENCES receipts(id),
    receipt_item_id TEXT REFERENCES receipt_items(id),
    confirmed_at INTEGER NOT NULL,
    CHECK ((receipt_id IS NULL) <> (receipt_item_id IS NULL)),
    UNIQUE (purchase_id, receipt_id),
    UNIQUE (purchase_id, receipt_item_id)
) STRICT;
