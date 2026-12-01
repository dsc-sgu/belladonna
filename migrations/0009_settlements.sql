CREATE TABLE obligations (
    id TEXT PRIMARY KEY,
    purchase_id TEXT REFERENCES purchases(id),
    counterparty_id TEXT NOT NULL REFERENCES counterparties(id),
    direction TEXT NOT NULL CHECK (direction IN ('payable', 'receivable')),
    currency_code TEXT NOT NULL CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    principal_minor INTEGER NOT NULL CHECK (principal_minor > 0),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    UNIQUE (id, currency_code)
) STRICT;

CREATE TABLE payments (
    id TEXT PRIMARY KEY,
    paid_on TEXT NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('incoming', 'outgoing')),
    currency_code TEXT NOT NULL CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    UNIQUE (id, currency_code)
) STRICT;

CREATE TABLE settlement_allocations (
    id TEXT PRIMARY KEY,
    payment_id TEXT NOT NULL,
    obligation_id TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    confirmed_at INTEGER NOT NULL,
    superseded_at INTEGER,
    FOREIGN KEY (payment_id, currency_code) REFERENCES payments(id, currency_code),
    FOREIGN KEY (obligation_id, currency_code) REFERENCES obligations(id, currency_code)
) STRICT;

CREATE INDEX active_settlements_payment ON settlement_allocations(payment_id) WHERE superseded_at IS NULL;
CREATE INDEX active_settlements_obligation ON settlement_allocations(obligation_id) WHERE superseded_at IS NULL;

CREATE TABLE command_outcomes (
    command_id TEXT PRIMARY KEY,
    command_kind TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    result_json TEXT NOT NULL CHECK (json_valid(result_json)),
    committed_at INTEGER NOT NULL
) STRICT;
