DROP VIEW receipt_items;
DROP VIEW receipt_settlements;

CREATE TABLE receipt_items (
    id TEXT PRIMARY KEY,
    receipt_id TEXT NOT NULL REFERENCES receipts(id),
    position INTEGER NOT NULL CHECK (position > 0),
    title TEXT NOT NULL,
    quantity_decimal TEXT,
    unit_price_minor INTEGER CHECK (unit_price_minor >= 0),
    amount_minor INTEGER NOT NULL CHECK (amount_minor >= 0),
    archived_at INTEGER
) STRICT;

CREATE INDEX receipt_items_document ON receipt_items(receipt_id, position, id);

INSERT INTO receipt_items
SELECT expense.id, expense.receipt_id, expense.receipt_position, expense.title,
       expense.quantity_decimal, expense.unit_price_cents, abs(expense.amount_cents),
       entity.archived_at
FROM expenses AS expense JOIN entities AS entity ON entity.id = expense.id
WHERE expense.origin_kind = 'receipt_item';

CREATE TABLE receipt_settlements (
    receipt_id TEXT NOT NULL REFERENCES receipts(id),
    method TEXT NOT NULL CHECK (method IN ('cash', 'electronic', 'advance', 'credit', 'other')),
    amount_minor INTEGER NOT NULL CHECK (amount_minor >= 0),
    PRIMARY KEY (receipt_id, method)
) STRICT;

INSERT INTO receipt_settlements
SELECT id, 'electronic', electronic_amount_minor FROM receipts WHERE electronic_amount_minor IS NOT NULL;

-- Keep the published legacy rows and document rows in sync until fiscal writers
-- switch to owning document rows directly. Note and category edits stay local to expenses.
CREATE TRIGGER project_receipt_item_insert AFTER INSERT ON expenses
WHEN NEW.origin_kind = 'receipt_item'
BEGIN
    INSERT INTO receipt_items
    VALUES (NEW.id, NEW.receipt_id, NEW.receipt_position, NEW.title, NEW.quantity_decimal,
            NEW.unit_price_cents, abs(NEW.amount_cents),
            (SELECT archived_at FROM entities WHERE id = NEW.id));
END;

CREATE TRIGGER project_receipt_item_update
AFTER UPDATE OF receipt_id, receipt_position, title, quantity_decimal, unit_price_cents, amount_cents ON expenses
WHEN NEW.origin_kind = 'receipt_item'
BEGIN
    UPDATE receipt_items
    SET receipt_id = NEW.receipt_id, position = NEW.receipt_position, title = NEW.title,
        quantity_decimal = NEW.quantity_decimal, unit_price_minor = NEW.unit_price_cents,
        amount_minor = abs(NEW.amount_cents)
    WHERE id = NEW.id;
END;

CREATE TRIGGER project_receipt_item_archive AFTER UPDATE OF archived_at ON entities
WHEN NEW.kind = 'expense' AND OLD.archived_at IS NOT NEW.archived_at
BEGIN
    UPDATE receipt_items SET archived_at = NEW.archived_at WHERE id = NEW.id;
END;

CREATE TRIGGER project_receipt_settlement_insert AFTER INSERT ON receipts
WHEN NEW.electronic_amount_minor IS NOT NULL
BEGIN
    INSERT INTO receipt_settlements VALUES (NEW.id, 'electronic', NEW.electronic_amount_minor);
END;

CREATE TRIGGER project_receipt_settlement_update AFTER UPDATE OF electronic_amount_minor ON receipts
WHEN OLD.electronic_amount_minor IS NOT NEW.electronic_amount_minor
BEGIN
    DELETE FROM receipt_settlements
    WHERE receipt_id = NEW.id AND method = 'electronic' AND NEW.electronic_amount_minor IS NULL;
    INSERT INTO receipt_settlements
    SELECT NEW.id, 'electronic', NEW.electronic_amount_minor WHERE NEW.electronic_amount_minor IS NOT NULL
    ON CONFLICT(receipt_id, method) DO UPDATE SET amount_minor = excluded.amount_minor;
END;
