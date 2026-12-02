CREATE TABLE purchase_annotations (
    purchase_id TEXT NOT NULL REFERENCES purchases(id),
    label TEXT NOT NULL CHECK (length(trim(label)) > 0),
    PRIMARY KEY (purchase_id, label)
) STRICT;

CREATE TABLE shop_counterparties (
    store_id TEXT PRIMARY KEY REFERENCES stores(id),
    counterparty_id TEXT NOT NULL REFERENCES counterparties(id),
    confirmed_at INTEGER NOT NULL
) STRICT;
