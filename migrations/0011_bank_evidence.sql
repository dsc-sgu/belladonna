CREATE TABLE bank_accounts (
    id TEXT PRIMARY KEY,
    provider_key TEXT NOT NULL,
    external_account_key TEXT NOT NULL,
    UNIQUE (provider_key, external_account_key)
) STRICT;

CREATE TABLE bank_statements (
    id TEXT PRIMARY KEY,
    connection_id TEXT NOT NULL REFERENCES connections(id),
    file_hash TEXT NOT NULL,
    imported_at INTEGER NOT NULL,
    UNIQUE (connection_id, file_hash)
) STRICT;

CREATE TABLE bank_entries (
    id TEXT PRIMARY KEY,
    bank_account_id TEXT NOT NULL REFERENCES bank_accounts(id),
    external_key TEXT NOT NULL CHECK (length(external_key) > 0),
    accounting_date TEXT NOT NULL,
    currency_code TEXT NOT NULL CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    signed_amount_minor INTEGER NOT NULL CHECK (signed_amount_minor <> 0),
    counterparty_name TEXT,
    UNIQUE (bank_account_id, external_key)
) STRICT;

CREATE TABLE statement_entries (
    statement_id TEXT NOT NULL REFERENCES bank_statements(id),
    entry_id TEXT NOT NULL REFERENCES bank_entries(id),
    source_record_id INTEGER NOT NULL REFERENCES source_records(id),
    PRIMARY KEY (statement_id, entry_id)
) STRICT;
