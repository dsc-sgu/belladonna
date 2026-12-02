DROP TRIGGER anytype_ledger_account_created;
DROP TRIGGER anytype_ledger_account_archived;
DROP TRIGGER anytype_ledger_transaction_created;
DROP TRIGGER anytype_ledger_transaction_description;

CREATE TRIGGER anytype_ledger_account_created AFTER INSERT ON ledger_accounts
BEGIN
    INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
    SELECT 'refresh_destination', id, CAST(unixepoch('subsec') * 1000 AS INTEGER), '{}' FROM anytype_ledger_destinations;
END;

CREATE TRIGGER anytype_ledger_account_archived AFTER UPDATE OF archived_at ON ledger_accounts
WHEN NEW.archived_at IS NOT OLD.archived_at
BEGIN
    INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
    SELECT 'refresh_destination', id, CAST(unixepoch('subsec') * 1000 AS INTEGER), '{}' FROM anytype_ledger_destinations;
END;

CREATE TRIGGER anytype_ledger_transaction_created AFTER INSERT ON ledger_transactions
BEGIN
    INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
    SELECT 'refresh_destination', id, CAST(unixepoch('subsec') * 1000 AS INTEGER), '{}' FROM anytype_ledger_destinations;
END;

CREATE TRIGGER anytype_ledger_transaction_description AFTER UPDATE OF description ON ledger_transactions
WHEN NEW.description IS NOT OLD.description
BEGIN
    INSERT INTO change_log(operation, destination_connection_id, recorded_at, payload_json)
    SELECT 'refresh_destination', id, CAST(unixepoch('subsec') * 1000 AS INTEGER), '{}' FROM anytype_ledger_destinations;
END;
