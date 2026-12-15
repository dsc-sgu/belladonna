CREATE TEMP VIEW movements AS
SELECT op.id AS operation_id, op.external_id, op.occurred_at, op.offset_seconds,
       (make_timestamp(epoch_us(op.occurred_at)) + op.offset_seconds * INTERVAL 1 SECOND)::DATE AS local_date,
       op.kind, op.description, op.category, op.bank_category, op.mcc, op.mcc_class,
       op.receipt_id, a.bank_id, m.account_id, m.asset_id, m.quantity, m.kind AS movement_kind,
       CASE WHEN asset.kind = 'currency' THEN m.asset_id END AS currency
FROM operations op, UNNEST(op.movements) AS legs(m)
JOIN accounts a ON a.id = m.account_id
JOIN assets asset ON asset.id = m.asset_id;

CREATE TEMP MACRO positions_at(cutoff) AS TABLE
SELECT account_id, asset_id, sum(quantity) AS quantity
FROM movements WHERE occurred_at <= cutoff
GROUP BY account_id, asset_id HAVING sum(quantity) <> 0;

CREATE TEMP VIEW positions AS SELECT * FROM positions_at(current_timestamp);

-- Не привязанные к банку чеки видны здесь, но не создают расходов.
CREATE TEMP VIEW receipt_items AS
SELECT r.id AS receipt_id, positions.ordinality AS position, item.*
FROM receipts r, UNNEST(r.items) WITH ORDINALITY AS positions(item, ordinality);

CREATE TEMP VIEW receipt_settlements AS
SELECT id AS receipt_id, method, amount
FROM receipts UNPIVOT (amount FOR method IN (
    electronic_amount AS electronic, cash_amount AS cash, advance_amount AS advance,
    credit_amount AS credit, other_amount AS other
));

CREATE TEMP VIEW purchase_debits AS
SELECT m.*, -m.quantity AS amount, r.items AS receipt_items,
       (epoch_us(r.occurred_at) - epoch_us(m.occurred_at)) // 1000000 AS receipt_delta_seconds
FROM movements m LEFT JOIN receipts r ON r.id = m.receipt_id
WHERE m.kind = 'purchase' AND m.movement_kind = 'principal' AND m.quantity < 0;

CREATE TEMP VIEW purchases AS
WITH debits AS (
    SELECT *, list_transform(receipt_items, lambda i: i.amount) AS amounts
    FROM purchase_debits
), checked AS (
    SELECT *, coalesce(receipt_id IS NOT NULL AND len(amounts) > 0
        AND list_count(amounts) = len(amounts) AND list_min(amounts) >= 0
        AND list_sum(amounts) = amount, false) AS detailed
    FROM debits
)
SELECT operation_id, bank_id, account_id, external_id, occurred_at, currency, mcc, category,
       item.title, item.amount, coalesce(item.purchase_class, 'Без класса') AS purchase_class,
       'receipt' AS source
FROM checked, UNNEST(receipt_items) AS positions(item) WHERE detailed
UNION ALL
SELECT operation_id, bank_id, account_id, external_id, occurred_at, currency, mcc, category,
       description, amount, coalesce(mcc_class, 'Без класса'),
       CASE WHEN receipt_id IS NULL THEN 'mcc_fallback' ELSE 'unreconciled' END
FROM checked WHERE NOT detailed;
