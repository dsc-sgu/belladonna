CREATE TABLE anytype_ledger_bindings (
    connection_id TEXT NOT NULL REFERENCES connections(id),
    external_type TEXT NOT NULL,
    external_id TEXT NOT NULL,
    ledger_account_id TEXT REFERENCES ledger_accounts(id),
    transaction_id TEXT REFERENCES ledger_transactions(id),
    posting_id TEXT REFERENCES postings(id),
    entity_id TEXT GENERATED ALWAYS AS (COALESCE(ledger_account_id, transaction_id, posting_id)) STORED,
    last_synced_fields_json TEXT NOT NULL CHECK (json_valid(last_synced_fields_json)),
    PRIMARY KEY (connection_id, external_type, external_id),
    UNIQUE (connection_id, external_type, entity_id),
    CHECK ((ledger_account_id IS NOT NULL) + (transaction_id IS NOT NULL) + (posting_id IS NOT NULL) = 1)
) STRICT;

CREATE VIEW anytype_ledger_destinations AS
SELECT c.id FROM connections c
WHERE c.provider_key = 'anytype' AND c.write_enabled AND c.removed_at IS NULL
  AND EXISTS (SELECT 1 FROM json_each(c.settings_json, '$.mappings') m
              WHERE m.value ->> '$.local_type' IN ('ledger_account', 'ledger_transaction', 'posting'));

CREATE TRIGGER anytype_ledger_account_created AFTER INSERT ON ledger_accounts
BEGIN
    INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
    SELECT 'refresh_destination', id, unixepoch(), '{}' FROM anytype_ledger_destinations;
END;

CREATE TRIGGER anytype_ledger_account_archived AFTER UPDATE OF archived_at ON ledger_accounts
WHEN NEW.archived_at IS NOT OLD.archived_at
BEGIN
    INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
    SELECT 'refresh_destination', id, unixepoch(), '{}' FROM anytype_ledger_destinations;
END;

CREATE TRIGGER anytype_ledger_transaction_created AFTER INSERT ON ledger_transactions
BEGIN
    INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
    SELECT 'refresh_destination', id, unixepoch(), '{}' FROM anytype_ledger_destinations;
END;
