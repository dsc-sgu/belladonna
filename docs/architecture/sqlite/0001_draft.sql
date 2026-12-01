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
        'receipt', 'expense', 'store', 'counterparty', 'expense_category', 'payment'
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
        'receipt', 'expense', 'store', 'counterparty', 'expense_category', 'payment'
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
    reported_total_cents INTEGER NOT NULL CHECK (reported_total_cents >= 0),
    item_total_cents    INTEGER CHECK (item_total_cents >= 0),
    detail_state        TEXT NOT NULL CHECK (detail_state IN ('missing', 'available')),
    store_id            TEXT REFERENCES stores (id),
    seller_json         TEXT CHECK (seller_json IS NULL OR json_valid(seller_json)),
    fiscal_json         TEXT CHECK (fiscal_json IS NULL OR json_valid(fiscal_json)),
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind),
    CHECK (detail_state = 'available' OR item_total_cents IS NULL)
) STRICT;

CREATE INDEX receipts_occurred_at ON receipts (occurred_at);

CREATE TABLE receipt_fiscal_ids (
    receipt_id       TEXT PRIMARY KEY REFERENCES receipts (id),
    drive_number     TEXT NOT NULL CHECK (length(drive_number) > 0),
    document_number  TEXT NOT NULL CHECK (length(document_number) > 0),
    fiscal_sign      TEXT NOT NULL CHECK (length(fiscal_sign) > 0),
    UNIQUE (drive_number, document_number, fiscal_sign)
) STRICT;

CREATE TABLE expenses (
    id                 TEXT PRIMARY KEY,
    kind               TEXT GENERATED ALWAYS AS ('expense') STORED,
    origin_kind        TEXT NOT NULL CHECK (origin_kind IN ('receipt_item', 'standalone')),
    title              TEXT NOT NULL,
    expense_date       TEXT NOT NULL,
    amount_cents       INTEGER NOT NULL,
    receipt_id         TEXT REFERENCES receipts (id),
    receipt_position   INTEGER CHECK (receipt_position > 0),
    -- Quantity is decimal text so a fractional quantity never uses binary floating point.
    quantity_decimal   TEXT,
    unit_price_cents   INTEGER CHECK (unit_price_cents >= 0),
    store_id           TEXT REFERENCES stores (id),
    counterparty_id    TEXT REFERENCES counterparties (id),
    category_id        TEXT REFERENCES expense_categories (id),
    note               TEXT,
    billing_from       TEXT,
    billing_to         TEXT,
    UNIQUE (id, origin_kind),
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind),
    CHECK (
        (origin_kind = 'receipt_item' AND receipt_id IS NOT NULL AND receipt_position IS NOT NULL AND store_id IS NULL)
        OR (origin_kind = 'standalone' AND receipt_id IS NULL AND receipt_position IS NULL)
    ),
    CHECK ((billing_from IS NULL) = (billing_to IS NULL)),
    CHECK (billing_from <= billing_to)
) STRICT;

CREATE INDEX expenses_receipt ON expenses (receipt_id, receipt_position);
CREATE INDEX expenses_report_date ON expenses (expense_date, category_id);

CREATE TABLE expense_matches (
    manual_expense_id TEXT NOT NULL,
    receipt_item_id   TEXT NOT NULL,
    manual_kind       TEXT GENERATED ALWAYS AS ('standalone') STORED,
    item_kind         TEXT GENERATED ALWAYS AS ('receipt_item') STORED,
    confirmed_at      INTEGER,
    PRIMARY KEY (manual_expense_id, receipt_item_id),
    FOREIGN KEY (manual_expense_id, manual_kind) REFERENCES expenses (id, origin_kind),
    FOREIGN KEY (receipt_item_id, item_kind) REFERENCES expenses (id, origin_kind),
    CHECK (manual_expense_id <> receipt_item_id)
) STRICT;

CREATE UNIQUE INDEX expense_matches_confirmed_manual
    ON expense_matches (manual_expense_id) WHERE confirmed_at IS NOT NULL;
CREATE UNIQUE INDEX expense_matches_confirmed_item
    ON expense_matches (receipt_item_id) WHERE confirmed_at IS NOT NULL;

-- Reserved for banking import. Current receipts and manual expenses do not require payments.

CREATE TABLE payment_operations (
    id              TEXT PRIMARY KEY,
    kind            TEXT GENERATED ALWAYS AS ('payment') STORED,
    occurred_at     TEXT NOT NULL,
    amount_cents    INTEGER NOT NULL CHECK (amount_cents >= 0),
    direction       TEXT NOT NULL CHECK (direction IN ('incoming', 'outgoing')),
    operation_class TEXT NOT NULL DEFAULT 'unclassified'
                    CHECK (operation_class IN ('unclassified', 'external', 'internal_transfer')),
    account_ref     TEXT,
    counterparty_id TEXT REFERENCES counterparties (id),
    FOREIGN KEY (id, kind) REFERENCES entities (id, kind)
) STRICT;

CREATE TABLE payment_expenses (
    payment_id   TEXT NOT NULL REFERENCES payment_operations (id),
    expense_id   TEXT NOT NULL REFERENCES expenses (id),
    confirmed_at INTEGER NOT NULL,
    PRIMARY KEY (payment_id, expense_id)
) STRICT;

-- Import provenance, instance bindings, and synchronization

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
