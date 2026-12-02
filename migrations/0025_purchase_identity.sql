CREATE TABLE purchase_aliases (
    alias_id TEXT PRIMARY KEY REFERENCES purchases(id),
    canonical_id TEXT NOT NULL REFERENCES purchases(id),
    confirmed_at INTEGER NOT NULL,
    CHECK (alias_id <> canonical_id)
) STRICT;

CREATE INDEX purchase_aliases_canonical ON purchase_aliases(canonical_id);

CREATE TABLE purchase_attributions (
    purchase_id TEXT NOT NULL REFERENCES purchases(id),
    receipt_item_id TEXT NOT NULL REFERENCES receipt_items(id),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    PRIMARY KEY (purchase_id, receipt_item_id)
) STRICT;

CREATE INDEX purchase_attributions_item ON purchase_attributions(receipt_item_id);
