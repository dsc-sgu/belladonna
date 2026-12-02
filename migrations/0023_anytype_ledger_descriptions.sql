CREATE TABLE transaction_description_owners (
    transaction_id TEXT PRIMARY KEY REFERENCES ledger_transactions(id),
    connection_id TEXT NOT NULL REFERENCES connections(id)
) STRICT;

CREATE TABLE transaction_description_conflicts (
    transaction_id TEXT NOT NULL REFERENCES ledger_transactions(id),
    connection_id TEXT NOT NULL REFERENCES connections(id),
    local_description TEXT NOT NULL,
    remote_description TEXT NOT NULL,
    previous_description TEXT,
    reason TEXT NOT NULL CHECK (reason IN ('owner', 'revision')),
    PRIMARY KEY (transaction_id, connection_id)
) STRICT;

CREATE TRIGGER anytype_ledger_transaction_description AFTER UPDATE OF description ON ledger_transactions
WHEN NEW.description IS NOT OLD.description
BEGIN
    INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
    SELECT 'refresh_destination', id, unixepoch(), '{}' FROM anytype_ledger_destinations;
END;
