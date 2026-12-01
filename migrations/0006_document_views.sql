-- Until writers are switched, document reads share identity and changes with the
-- previous schema. JSON v1 retains the signed amount on its expense projection.
CREATE VIEW receipt_items AS
SELECT expense.id, expense.receipt_id, expense.receipt_position AS position,
       expense.title, expense.quantity_decimal,
       expense.unit_price_cents AS unit_price_minor,
       abs(expense.amount_cents) AS amount_minor
FROM expenses AS expense
JOIN entities AS entity ON entity.id = expense.id
WHERE expense.origin_kind = 'receipt_item' AND entity.archived_at IS NULL;

CREATE VIEW receipt_settlements AS
SELECT id AS receipt_id, 'electronic' AS method, electronic_amount_minor AS amount_minor
FROM receipts
WHERE electronic_amount_minor IS NOT NULL;
