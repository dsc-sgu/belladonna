-- Belladona. SQLite 3.38+ with JSON functions.
-- The application enables foreign keys on each connection. This pragma also
-- allows the draft to be loaded directly into an empty interactive database.
PRAGMA foreign_keys = ON;

-- Settings and configured connections

CREATE TABLE connections (
    id                TEXT PRIMARY KEY,
    provider_key      TEXT NOT NULL,
    name              TEXT NOT NULL,
    external_scope_id TEXT,
    read_enabled      INTEGER NOT NULL CHECK (read_enabled IN (0, 1)),
    write_enabled     INTEGER NOT NULL CHECK (write_enabled IN (0, 1)),
    selected          INTEGER NOT NULL DEFAULT 0 CHECK (selected IN (0, 1)),
    settings_json     TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(settings_json)),
    credential_ref    TEXT,
    config_revision   INTEGER NOT NULL DEFAULT 1 CHECK (config_revision > 0),
    removed_at        INTEGER,
    CHECK (read_enabled = 1 OR write_enabled = 1),
    CHECK (removed_at IS NULL OR selected = 0)
) STRICT;

CREATE UNIQUE INDEX connections_fns_active_account
    ON connections (external_scope_id)
    WHERE provider_key = 'fns' AND removed_at IS NULL AND external_scope_id IS NOT NULL;

CREATE TABLE reminder_settings (
    id              INTEGER PRIMARY KEY CHECK (id = 1),
    cron_expression TEXT NOT NULL,
    enabled         INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1))
) STRICT;

CREATE TABLE type_mappings (
    id             TEXT PRIMARY KEY,
    connection_id  TEXT NOT NULL REFERENCES connections (id),
    local_type     TEXT NOT NULL CHECK (local_type IN (
        'receipt', 'receipt_item', 'purchase', 'purchase_item', 'bank_entry', 'transfer', 'refund',
        'store', 'counterparty', 'expense_category', 'payment',
        'ledger_account', 'ledger_transaction', 'posting'
    )),
    external_type  TEXT NOT NULL,
    UNIQUE (connection_id, local_type)
) STRICT;

CREATE TABLE field_mappings (
    type_mapping_id TEXT NOT NULL REFERENCES type_mappings (id) ON DELETE CASCADE,
    local_field     TEXT NOT NULL,
    external_field  TEXT NOT NULL,
    direction       TEXT NOT NULL CHECK (direction IN ('import', 'export', 'both')),
    conversion_json TEXT CHECK (conversion_json IS NULL OR json_valid(conversion_json)),
    PRIMARY KEY (type_mapping_id, local_field)
) STRICT;

-- Local history and stable identities

CREATE TABLE entities (
    id             TEXT PRIMARY KEY,
    kind           TEXT NOT NULL CHECK (kind IN (
        'receipt', 'receipt_item', 'purchase', 'purchase_item', 'bank_entry', 'transfer', 'refund',
        'store', 'counterparty', 'expense_category', 'payment',
        'ledger_account', 'ledger_transaction', 'posting'
    )),
    archived_at    INTEGER,
    merged_into_id TEXT,
    UNIQUE (id, kind),
    FOREIGN KEY (merged_into_id, kind) REFERENCES entities (id, kind),
    CHECK (merged_into_id IS NULL OR (merged_into_id <> id AND archived_at IS NOT NULL))
) STRICT;

CREATE INDEX entities_merged_into ON entities (merged_into_id)
    WHERE merged_into_id IS NOT NULL;

CREATE TABLE stores (
    id      TEXT PRIMARY KEY,
    kind    TEXT GENERATED ALWAYS AS ('store') STORED,
    name    TEXT NOT NULL,
    address TEXT,
    counterparty_id TEXT REFERENCES counterparties(id),
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind)
) STRICT;

CREATE TABLE counterparties (
    id    TEXT PRIMARY KEY,
    kind  TEXT GENERATED ALWAYS AS ('counterparty') STORED,
    name  TEXT NOT NULL,
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind)
) STRICT;

CREATE TABLE expense_categories (
    id    TEXT PRIMARY KEY,
    kind  TEXT GENERATED ALWAYS AS ('expense_category') STORED,
    name  TEXT NOT NULL,
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind)
) STRICT;

CREATE TABLE receipts (
    id                  TEXT PRIMARY KEY,
    kind                TEXT GENERATED ALWAYS AS ('receipt') STORED,
    occurred_at         TEXT NOT NULL,
    fiscal_operation    TEXT CHECK (fiscal_operation IN (
        'sale', 'sale_return', 'expense', 'expense_return'
    )),
    currency_code       TEXT CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    reported_total_minor INTEGER NOT NULL CHECK (reported_total_minor >= 0),
    item_total_minor    INTEGER CHECK (item_total_minor >= 0),
    detail_state        TEXT NOT NULL CHECK (detail_state IN ('missing', 'available')),
    store_id            TEXT REFERENCES stores (id),
    seller_json         TEXT CHECK (seller_json IS NULL OR json_valid(seller_json)),
    fiscal_json         TEXT CHECK (fiscal_json IS NULL OR json_valid(fiscal_json)),
    UNIQUE (id, currency_code),
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind),
    CHECK (detail_state = 'available' OR item_total_minor IS NULL)
) STRICT;

CREATE INDEX receipts_occurred_at ON receipts (occurred_at);

CREATE TABLE receipt_fiscal_ids (
    receipt_id       TEXT PRIMARY KEY REFERENCES receipts (id),
    drive_number     TEXT NOT NULL CHECK (length(drive_number) > 0),
    document_number  TEXT NOT NULL CHECK (length(document_number) > 0),
    fiscal_sign      TEXT NOT NULL CHECK (length(fiscal_sign) > 0),
    UNIQUE (drive_number, document_number, fiscal_sign)
) STRICT;

CREATE TABLE receipt_items (
    id TEXT PRIMARY KEY,
    kind TEXT GENERATED ALWAYS AS ('receipt_item') STORED,
    receipt_id TEXT NOT NULL REFERENCES receipts(id),
    position INTEGER NOT NULL CHECK (position > 0),
    title TEXT NOT NULL,
    quantity_decimal TEXT,
    unit_price_minor INTEGER CHECK (unit_price_minor >= 0),
    amount_minor INTEGER NOT NULL CHECK (amount_minor >= 0),
    archived_at INTEGER,
    FOREIGN KEY (id, kind) REFERENCES entities(id, kind)
) STRICT;

CREATE UNIQUE INDEX receipt_items_active_position
    ON receipt_items(receipt_id, position) WHERE archived_at IS NULL;

CREATE TABLE receipt_settlements (
    receipt_id TEXT NOT NULL REFERENCES receipts(id),
    method TEXT NOT NULL CHECK (method IN ('cash', 'electronic', 'advance', 'credit', 'other')),
    amount_minor INTEGER NOT NULL CHECK (amount_minor >= 0),
    PRIMARY KEY (receipt_id, method)
) STRICT;

CREATE TABLE bank_accounts (
    id                   TEXT PRIMARY KEY,
    provider_key         TEXT NOT NULL CHECK (length(provider_key) > 0),
    external_account_key TEXT NOT NULL CHECK (length(external_account_key) > 0),
    UNIQUE (provider_key, external_account_key)
) STRICT;

CREATE TABLE bank_cards (
    id                TEXT PRIMARY KEY,
    bank_account_id   TEXT NOT NULL REFERENCES bank_accounts (id),
    external_card_key TEXT CHECK (length(external_card_key) > 0),
    display_name      TEXT CHECK (length(trim(display_name)) > 0),
    last_four         TEXT CHECK (last_four GLOB '[0-9][0-9][0-9][0-9]'),
    expires_in_month  TEXT CHECK (
        expires_in_month GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]'
        AND substr(expires_in_month, 6, 2) BETWEEN '01' AND '12'
    ),
    status            TEXT NOT NULL DEFAULT 'unknown' CHECK (status IN ('unknown', 'active', 'closed')),
    UNIQUE (bank_account_id, external_card_key),
    UNIQUE (id, bank_account_id)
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
    kind TEXT GENERATED ALWAYS AS ('bank_entry') STORED,
    bank_account_id TEXT NOT NULL REFERENCES bank_accounts(id),
    external_key TEXT NOT NULL CHECK (length(external_key) > 0),
    bank_card_id TEXT,
    card_origin TEXT CHECK (card_origin IN ('bank', 'manual')),
    accounting_date TEXT NOT NULL,
    currency_code TEXT NOT NULL CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    signed_amount_minor INTEGER NOT NULL CHECK (signed_amount_minor <> 0),
    UNIQUE (bank_account_id, external_key),
    FOREIGN KEY (id, kind) REFERENCES entities(id, kind),
    FOREIGN KEY (bank_card_id, bank_account_id) REFERENCES bank_cards(id, bank_account_id),
    CHECK ((bank_card_id IS NULL) = (card_origin IS NULL))
) STRICT;

CREATE TABLE statement_entries (
    statement_id TEXT NOT NULL REFERENCES bank_statements(id),
    entry_id TEXT NOT NULL REFERENCES bank_entries(id),
    PRIMARY KEY (statement_id, entry_id)
) STRICT;

CREATE TABLE source_records (
    id             INTEGER PRIMARY KEY,
    connection_id  TEXT NOT NULL REFERENCES connections (id),
    record_kind    TEXT NOT NULL,
    record_key     TEXT NOT NULL,
    content_hash   TEXT NOT NULL,
    observed_at    INTEGER NOT NULL,
    payload_json   TEXT NOT NULL CHECK (json_valid(payload_json)),
    UNIQUE (connection_id, record_kind, record_key, content_hash)
) STRICT;

CREATE TABLE source_entity_links (
    source_record_id INTEGER NOT NULL REFERENCES source_records (id),
    entity_id        TEXT NOT NULL REFERENCES entities (id),
    PRIMARY KEY (source_record_id, entity_id)
) STRICT;

CREATE INDEX source_entity_links_entity ON source_entity_links (entity_id);

-- Economic facts. Evidence confirms a fact without changing its identity.
CREATE TABLE purchases (
    id TEXT PRIMARY KEY,
    kind TEXT GENERATED ALWAYS AS ('purchase') STORED,
    acquired_on TEXT NOT NULL,
    title TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor >= 0),
    currency_code TEXT CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    counterparty_id TEXT REFERENCES counterparties(id),
    store_id TEXT REFERENCES stores(id),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    FOREIGN KEY (id, kind) REFERENCES entities(id, kind)
) STRICT;

CREATE TABLE purchase_items (
    id TEXT PRIMARY KEY,
    kind TEXT GENERATED ALWAYS AS ('purchase_item') STORED,
    purchase_id TEXT NOT NULL REFERENCES purchases(id),
    title TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor >= 0),
    FOREIGN KEY (id, kind) REFERENCES entities(id, kind)
) STRICT;

CREATE TABLE purchase_aliases (
    alias_id TEXT PRIMARY KEY REFERENCES purchases(id),
    canonical_id TEXT NOT NULL REFERENCES purchases(id),
    confirmed_at INTEGER NOT NULL,
    CHECK (alias_id <> canonical_id)
) STRICT;

CREATE TABLE receipt_item_attributions (
    id TEXT PRIMARY KEY,
    receipt_item_id TEXT NOT NULL REFERENCES receipt_items(id),
    purchase_id TEXT NOT NULL REFERENCES purchases(id),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    confirmed_at INTEGER NOT NULL,
    superseded_at INTEGER
) STRICT;

CREATE INDEX active_attributions_item
    ON receipt_item_attributions(receipt_item_id) WHERE superseded_at IS NULL;

CREATE TABLE obligations (
    id TEXT PRIMARY KEY,
    purchase_id TEXT REFERENCES purchases(id),
    counterparty_id TEXT NOT NULL REFERENCES counterparties(id),
    direction TEXT NOT NULL CHECK (direction IN ('payable', 'receivable')),
    currency_code TEXT NOT NULL CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    principal_minor INTEGER NOT NULL CHECK (principal_minor >= 0),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    UNIQUE (id, currency_code)
) STRICT;

CREATE TABLE funding_sources (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('bank', 'cash', 'wallet', 'other_party')),
    bank_account_id TEXT UNIQUE REFERENCES bank_accounts(id),
    counterparty_id TEXT REFERENCES counterparties(id),
    label TEXT NOT NULL,
    CHECK ((kind = 'bank') = (bank_account_id IS NOT NULL)),
    CHECK ((kind = 'other_party') = (counterparty_id IS NOT NULL))
) STRICT;

CREATE TABLE payments (
    id TEXT PRIMARY KEY,
    kind TEXT GENERATED ALWAYS AS ('payment') STORED,
    bank_entry_id TEXT UNIQUE REFERENCES bank_entries(id),
    funding_source_id TEXT REFERENCES funding_sources(id),
    paid_on TEXT NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('incoming', 'outgoing')),
    currency_code TEXT NOT NULL CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]'),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    UNIQUE (id, currency_code),
    FOREIGN KEY (id, kind) REFERENCES entities(id, kind)
) STRICT;

CREATE TABLE evidence_links (
    event_id TEXT NOT NULL,
    event_kind TEXT NOT NULL CHECK (event_kind IN ('purchase', 'purchase_item', 'payment', 'transfer', 'refund')),
    evidence_id TEXT NOT NULL,
    evidence_kind TEXT NOT NULL CHECK (evidence_kind IN ('receipt', 'receipt_item', 'bank_entry')),
    role TEXT NOT NULL CHECK (length(role) > 0),
    confirmed_at INTEGER NOT NULL,
    PRIMARY KEY (event_id, evidence_id, role),
    FOREIGN KEY (event_id, event_kind) REFERENCES entities(id, kind),
    FOREIGN KEY (evidence_id, evidence_kind) REFERENCES entities(id, kind)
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

CREATE TABLE payment_designations (
    id TEXT PRIMARY KEY,
    payment_id TEXT NOT NULL REFERENCES payments(id),
    kind TEXT NOT NULL CHECK (kind IN ('direct', 'advance', 'overpayment')),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    description TEXT NOT NULL,
    counterparty_id TEXT REFERENCES counterparties(id),
    confirmed_at INTEGER NOT NULL,
    superseded_at INTEGER,
    CHECK (kind = 'direct' OR counterparty_id IS NOT NULL)
) STRICT;

CREATE TABLE transfers (
    id TEXT PRIMARY KEY,
    kind TEXT GENERATED ALWAYS AS ('transfer') STORED,
    currency_code TEXT NOT NULL,
    outgoing_id TEXT UNIQUE,
    incoming_id TEXT UNIQUE,
    principal_minor INTEGER NOT NULL CHECK (principal_minor > 0),
    CHECK (outgoing_id IS NOT NULL OR incoming_id IS NOT NULL),
    CHECK (outgoing_id <> incoming_id),
    FOREIGN KEY (id, kind) REFERENCES entities(id, kind),
    FOREIGN KEY (outgoing_id, currency_code) REFERENCES payments(id, currency_code),
    FOREIGN KEY (incoming_id, currency_code) REFERENCES payments(id, currency_code)
) STRICT;

CREATE TABLE refunds (
    id TEXT PRIMARY KEY,
    kind TEXT GENERATED ALWAYS AS ('refund') STORED,
    credit_payment_id TEXT NOT NULL REFERENCES payments(id),
    purchase_id TEXT REFERENCES purchases(id),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    FOREIGN KEY (id, kind) REFERENCES entities(id, kind)
) STRICT;

CREATE TABLE advance_resolutions (
    id TEXT PRIMARY KEY,
    designation_id TEXT NOT NULL REFERENCES payment_designations(id),
    obligation_id TEXT REFERENCES obligations(id),
    refund_payment_id TEXT REFERENCES payments(id),
    applied_on TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    superseded_at INTEGER,
    CHECK ((obligation_id IS NOT NULL) <> (refund_payment_id IS NOT NULL))
) STRICT;

CREATE INDEX active_advance_resolutions_designation
    ON advance_resolutions(designation_id) WHERE superseded_at IS NULL;
CREATE INDEX active_advance_resolutions_obligation
    ON advance_resolutions(obligation_id) WHERE superseded_at IS NULL;

-- Payment budget: write commands read this view under a write reservation.
-- Fees included in a payment are direct designations. An advance application
-- uses the designation balance instead of consuming its original payment again.
CREATE VIEW active_payment_uses AS
SELECT payment_id, 'settlement' AS use_kind, id AS use_id, amount_minor
 FROM settlement_allocations WHERE superseded_at IS NULL
UNION ALL SELECT payment_id, kind, id, amount_minor
 FROM payment_designations WHERE superseded_at IS NULL
UNION ALL SELECT outgoing_id, 'transfer_out', id, principal_minor
 FROM transfers WHERE outgoing_id IS NOT NULL
UNION ALL SELECT incoming_id, 'transfer_in', id, principal_minor
 FROM transfers WHERE incoming_id IS NOT NULL
UNION ALL SELECT credit_payment_id, 'refund', id, amount_minor FROM refunds
UNION ALL SELECT refund_payment_id, 'advance_refund', id, amount_minor
 FROM advance_resolutions WHERE superseded_at IS NULL AND refund_payment_id IS NOT NULL;

CREATE TABLE payment_reviews (
    id TEXT PRIMARY KEY,
    bank_entry_id TEXT NOT NULL UNIQUE REFERENCES bank_entries(id),
    state TEXT NOT NULL CHECK (state IN ('pending', 'confirmed', 'separate')),
    revision INTEGER NOT NULL CHECK (revision > 0),
    candidates_json TEXT NOT NULL CHECK (json_valid(candidates_json)),
    reasons_json TEXT NOT NULL CHECK (json_valid(reasons_json)),
    chosen_payment_id TEXT REFERENCES payments(id),
    CHECK ((state = 'confirmed') = (chosen_payment_id IS NOT NULL))
) STRICT;

-- Ledger. The application validates aggregate balances, allocation limits, date coverage,
-- non-overlapping periods and allocation totals in one write transaction.

CREATE TABLE books (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    currency_code TEXT NOT NULL CHECK (currency_code = 'RUB'),
    recognition_policy TEXT NOT NULL DEFAULT 'cash' CHECK (recognition_policy IN ('cash')),
    UNIQUE (id, currency_code)
) STRICT;

CREATE TABLE ledger_accounts (
    id            TEXT PRIMARY KEY,
    kind          TEXT GENERATED ALWAYS AS ('ledger_account') STORED,
    book_id       TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    parent_id     TEXT,
    name          TEXT NOT NULL,
    accounting_start_date TEXT,
    opening_transaction_id TEXT UNIQUE,
    account_type  TEXT NOT NULL CHECK (account_type IN ('asset', 'liability', 'equity', 'income', 'expense')),
    account_role  TEXT CHECK (account_role IN ('unallocated', 'opening_balance', 'money_in_transit')),
    UNIQUE (id, book_id),
    UNIQUE (id, book_id, currency_code),
    UNIQUE (book_id, account_role),
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind),
    FOREIGN KEY (book_id, currency_code) REFERENCES books (id, currency_code),
    FOREIGN KEY (parent_id, book_id) REFERENCES ledger_accounts (id, book_id),
    FOREIGN KEY (opening_transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions (id, book_id, currency_code),
    CHECK (parent_id IS NULL OR parent_id <> id)
) STRICT;

CREATE TABLE accounting_periods (
    id        TEXT PRIMARY KEY,
    book_id   TEXT NOT NULL REFERENCES books (id),
    starts_on TEXT NOT NULL,
    ends_on   TEXT NOT NULL,
    status    TEXT NOT NULL CHECK (status IN ('open', 'closed')),
    UNIQUE (book_id, starts_on),
    CHECK (starts_on <= ends_on)
) STRICT;

CREATE TABLE bank_account_mappings (
    book_id         TEXT NOT NULL,
    bank_account_id TEXT NOT NULL REFERENCES bank_accounts (id),
    account_id      TEXT NOT NULL,
    PRIMARY KEY (book_id, bank_account_id),
    FOREIGN KEY (account_id, book_id) REFERENCES ledger_accounts (id, book_id)
) STRICT;

CREATE TABLE category_account_mappings (
    book_id     TEXT NOT NULL,
    category_id TEXT NOT NULL REFERENCES expense_categories (id),
    account_id  TEXT NOT NULL,
    PRIMARY KEY (book_id, category_id),
    FOREIGN KEY (account_id, book_id) REFERENCES ledger_accounts (id, book_id)
) STRICT;

CREATE TABLE ledger_transactions (
    id              TEXT PRIMARY KEY,
    kind            TEXT GENERATED ALWAYS AS ('ledger_transaction') STORED,
    book_id         TEXT NOT NULL,
    currency_code   TEXT NOT NULL,
    accounting_date TEXT NOT NULL,
    transaction_kind TEXT NOT NULL CHECK (transaction_kind IN (
        'opening_balance', 'bank_movement', 'manual_payment', 'allocation',
        'allocation_adjustment', 'own_transfer', 'manual', 'manual_reversal', 'refund'
    )),
    description     TEXT,
    revision        INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    reverses_id     TEXT UNIQUE,
    reversal_reason TEXT CHECK (length(trim(reversal_reason)) > 0),
    recorded_at     INTEGER NOT NULL,
    UNIQUE (id, book_id),
    UNIQUE (id, book_id, currency_code),
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind),
    FOREIGN KEY (book_id, currency_code) REFERENCES books (id, currency_code),
    FOREIGN KEY (reverses_id, book_id, currency_code)
        REFERENCES ledger_transactions (id, book_id, currency_code),
    CHECK (reverses_id IS NULL OR reverses_id <> id),
    CHECK ((transaction_kind = 'manual_reversal') = (reverses_id IS NOT NULL)),
    CHECK ((reverses_id IS NULL) = (reversal_reason IS NULL))
) STRICT;

CREATE INDEX ledger_transactions_book_date
    ON ledger_transactions (book_id, accounting_date, id);

CREATE TABLE postings (
    id             TEXT PRIMARY KEY,
    kind           TEXT GENERATED ALWAYS AS ('posting') STORED,
    book_id        TEXT NOT NULL,
    transaction_id TEXT NOT NULL,
    account_id     TEXT NOT NULL,
    currency_code  TEXT NOT NULL,
    side           TEXT NOT NULL CHECK (side IN ('debit', 'credit')),
    amount_minor   INTEGER NOT NULL CHECK (amount_minor > 0),
    UNIQUE (id, book_id, currency_code),
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind),
    FOREIGN KEY (transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions (id, book_id, currency_code),
    FOREIGN KEY (account_id, book_id, currency_code)
        REFERENCES ledger_accounts (id, book_id, currency_code)
) STRICT;

CREATE INDEX postings_transaction ON postings (transaction_id);
CREATE INDEX postings_account ON postings (account_id, transaction_id);

CREATE TABLE bank_posting_links (
    book_id TEXT NOT NULL,
    bank_entry_id TEXT NOT NULL REFERENCES bank_entries(id),
    posting_id TEXT NOT NULL UNIQUE,
    currency_code TEXT NOT NULL,
    reconciled_at INTEGER,
    PRIMARY KEY (book_id, bank_entry_id),
    FOREIGN KEY (posting_id, book_id, currency_code) REFERENCES postings(id, book_id, currency_code)
) STRICT;

-- Confirmed book-specific classification. A fact can have several parts.
CREATE TABLE recognition_classifications (
    id TEXT PRIMARY KEY,
    book_id TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('settlement', 'designation', 'refund', 'advance_resolution')),
    source_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    recorded_at INTEGER NOT NULL,
    superseded_at INTEGER,
    FOREIGN KEY (account_id, book_id, currency_code)
        REFERENCES ledger_accounts(id, book_id, currency_code)
) STRICT;

CREATE TABLE recognition_links (
    book_id TEXT NOT NULL,
    recognition_key TEXT NOT NULL,
    origin_kind TEXT NOT NULL CHECK (origin_kind IN (
        'bank_entry', 'payment', 'settlement', 'designation', 'advance_resolution', 'transfer_leg', 'refund', 'opening'
    )),
    origin_id TEXT NOT NULL,
    transaction_id TEXT NOT NULL,
    PRIMARY KEY (book_id, recognition_key),
    FOREIGN KEY (transaction_id, book_id) REFERENCES ledger_transactions(id, book_id)
) STRICT;

CREATE TABLE purchase_annotations (
    purchase_id TEXT NOT NULL REFERENCES purchases(id),
    category_id TEXT NOT NULL REFERENCES expense_categories(id),
    PRIMARY KEY (purchase_id, category_id)
) STRICT;

CREATE TABLE posting_annotations (
    posting_id TEXT NOT NULL REFERENCES postings(id),
    category_id TEXT NOT NULL REFERENCES expense_categories(id),
    PRIMARY KEY (posting_id, category_id)
) STRICT;

CREATE TABLE ledger_transaction_changes (
    id               INTEGER PRIMARY KEY,
    book_id          TEXT NOT NULL,
    transaction_id   TEXT NOT NULL,
    replaced_at      INTEGER NOT NULL,
    -- Snapshot of superseded transactions, postings and linked source IDs.
    before_json      TEXT NOT NULL CHECK (json_valid(before_json)),
    FOREIGN KEY (transaction_id, book_id) REFERENCES ledger_transactions (id, book_id)
) STRICT;

CREATE TABLE entity_bindings (
    id                      TEXT PRIMARY KEY,
    connection_id           TEXT NOT NULL REFERENCES connections (id),
    external_type           TEXT NOT NULL,
    external_id             TEXT NOT NULL,
    entity_id               TEXT NOT NULL REFERENCES entities (id),
    last_synced_fields_json TEXT
        CHECK (last_synced_fields_json IS NULL OR json_valid(last_synced_fields_json)),
    state                   TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'hidden', 'archived')),
    UNIQUE (connection_id, external_type, external_id)
) STRICT;

CREATE INDEX entity_bindings_entity ON entity_bindings (entity_id, connection_id);

CREATE TABLE entity_field_owners (
    entity_id      TEXT NOT NULL REFERENCES entities (id),
    field_key      TEXT NOT NULL,
    connection_id  TEXT NOT NULL REFERENCES connections (id),
    PRIMARY KEY (entity_id, field_key)
) STRICT;

CREATE TABLE entity_field_conflicts (
    id                   TEXT PRIMARY KEY,
    canonical_entity_id  TEXT NOT NULL REFERENCES entities (id),
    conflicting_entity_id TEXT NOT NULL REFERENCES entities (id),
    field_key            TEXT NOT NULL,
    canonical_value_json TEXT NOT NULL CHECK (json_valid(canonical_value_json)),
    conflicting_value_json TEXT NOT NULL CHECK (json_valid(conflicting_value_json)),
    detected_at          INTEGER NOT NULL,
    resolved_at          INTEGER,
    CHECK (canonical_entity_id <> conflicting_entity_id)
) STRICT;

CREATE TABLE source_checkpoints (
    connection_id TEXT PRIMARY KEY REFERENCES connections (id),
    cursor_json   TEXT NOT NULL CHECK (json_valid(cursor_json))
) STRICT;

CREATE TABLE command_outcomes (
    command_id TEXT PRIMARY KEY,
    command_kind TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    result_json TEXT NOT NULL CHECK (json_valid(result_json)),
    committed_at INTEGER NOT NULL
) STRICT;

CREATE TABLE sync_runs (
    id           TEXT PRIMARY KEY,
    state        TEXT NOT NULL CHECK (state IN ('running', 'succeeded', 'partial', 'failed', 'interrupted')),
    phase        TEXT NOT NULL CHECK (phase IN ('prepare', 'read', 'write', 'finished')),
    started_at   INTEGER NOT NULL,
    finished_at  INTEGER,
    CHECK (
        (state = 'running' AND phase <> 'finished' AND finished_at IS NULL)
        OR (state <> 'running' AND phase = 'finished' AND finished_at IS NOT NULL)
    )
) STRICT;

CREATE UNIQUE INDEX sync_runs_single_active ON sync_runs ((1)) WHERE state = 'running';

CREATE TABLE sync_run_connections (
    run_id                 TEXT NOT NULL REFERENCES sync_runs (id),
    connection_id          TEXT NOT NULL REFERENCES connections (id),
    config_snapshot_json   TEXT NOT NULL CHECK (json_valid(config_snapshot_json)),
    read_status            TEXT CHECK (read_status IN ('pending', 'running', 'succeeded', 'partial', 'failed', 'skipped', 'interrupted')),
    write_status           TEXT CHECK (write_status IN ('pending', 'running', 'succeeded', 'partial', 'failed', 'skipped', 'interrupted')),
    progress_json          TEXT CHECK (progress_json IS NULL OR json_valid(progress_json)),
    error_json             TEXT CHECK (error_json IS NULL OR json_valid(error_json)),
    PRIMARY KEY (run_id, connection_id)
) STRICT;

CREATE TABLE change_log (
    seq                       INTEGER PRIMARY KEY AUTOINCREMENT,
    operation                 TEXT NOT NULL CHECK (operation IN ('upsert', 'archive', 'merge', 'refresh_destination')),
    entity_id                 TEXT REFERENCES entities (id),
    binding_id                TEXT REFERENCES entity_bindings (id),
    destination_connection_id TEXT REFERENCES connections (id),
    recorded_at               INTEGER NOT NULL,
    payload_json              TEXT NOT NULL CHECK (json_valid(payload_json)),
    CHECK (
        (operation = 'refresh_destination' AND destination_connection_id IS NOT NULL)
        OR (operation <> 'refresh_destination' AND (entity_id IS NOT NULL OR binding_id IS NOT NULL))
    )
) STRICT;

CREATE TABLE destination_checkpoints (
    connection_id       TEXT PRIMARY KEY REFERENCES connections (id),
    snapshot_completed  INTEGER NOT NULL DEFAULT 0 CHECK (snapshot_completed IN (0, 1)),
    last_change_seq     INTEGER REFERENCES change_log (seq),
    CHECK (snapshot_completed = 1 OR last_change_seq IS NULL)
) STRICT;

CREATE TABLE delivery_plans (
    id                  TEXT PRIMARY KEY,
    connection_id       TEXT NOT NULL REFERENCES connections (id),
    destination_scope   TEXT NOT NULL,
    config_revision     INTEGER NOT NULL CHECK (config_revision > 0),
    batch_kind          TEXT NOT NULL CHECK (batch_kind IN ('snapshot', 'changes')),
    from_change_seq     INTEGER REFERENCES change_log (seq),
    through_change_seq  INTEGER REFERENCES change_log (seq),
    state               TEXT NOT NULL CHECK (state IN ('pending', 'completed', 'superseded')),
    created_at          INTEGER NOT NULL,
    finished_at         INTEGER,
    CHECK ((state = 'pending') = (finished_at IS NULL)),
    CHECK (batch_kind = 'changes' OR from_change_seq IS NULL),
    CHECK (batch_kind = 'snapshot' OR through_change_seq IS NOT NULL),
    CHECK (from_change_seq IS NULL OR (through_change_seq IS NOT NULL AND through_change_seq > from_change_seq))
) STRICT;

CREATE UNIQUE INDEX delivery_plans_one_pending
    ON delivery_plans (connection_id) WHERE state = 'pending';

CREATE TABLE delivery_operations (
    operation_key  TEXT PRIMARY KEY,
    plan_id        TEXT NOT NULL REFERENCES delivery_plans (id),
    ordinal        INTEGER NOT NULL CHECK (ordinal > 0),
    state          TEXT NOT NULL CHECK (state IN ('queued', 'in_flight', 'unknown', 'failed', 'confirmed')),
    payload_json   TEXT NOT NULL CHECK (json_valid(payload_json)),
    request_json   TEXT CHECK (request_json IS NULL OR json_valid(request_json)),
    ack_json       TEXT CHECK (ack_json IS NULL OR json_valid(ack_json)),
    updated_at     INTEGER NOT NULL,
    UNIQUE (plan_id, ordinal),
    CHECK (state NOT IN ('in_flight', 'unknown', 'confirmed') OR request_json IS NOT NULL),
    CHECK ((state = 'confirmed') = (ack_json IS NOT NULL))
) STRICT;

CREATE UNIQUE INDEX delivery_operations_one_pending
    ON delivery_operations (plan_id) WHERE state IN ('in_flight', 'unknown');
