CREATE TEMP VIEW movements AS
SELECT op.id AS operation_id, op.external_id, op.occurred_at, op.offset_seconds,
       (make_timestamp(epoch_us(op.occurred_at)) + op.offset_seconds * INTERVAL 1 SECOND)::DATE AS local_date,
       op.kind, op.description, op.category, op.bank_category, op.mcc, op.mcc_class,
       op.receipt, a.bank_id, m.account_id, m.asset_id, m.quantity, m.kind AS movement_kind,
       CASE WHEN asset.kind = 'currency' THEN m.asset_id END AS currency
FROM operations op, UNNEST(op.movements) AS legs(m)
JOIN accounts a ON a.id = m.account_id
JOIN assets asset ON asset.id = m.asset_id;

CREATE TEMP MACRO positions_at(cutoff) AS TABLE
SELECT account_id, asset_id, sum(quantity) AS quantity
FROM movements WHERE occurred_at <= cutoff
GROUP BY account_id, asset_id HAVING sum(quantity) <> 0;

CREATE TEMP VIEW positions AS SELECT * FROM positions_at(current_timestamp);

CREATE TEMP VIEW purchase_debits AS
SELECT *, -quantity AS amount FROM movements
WHERE kind = 'purchase' AND movement_kind = 'principal' AND quantity < 0;

CREATE TEMP VIEW purchases AS
WITH debits AS (
    SELECT *, list_transform(receipt.items, lambda i: i.amount) AS amounts
    FROM purchase_debits
), checked AS (
    SELECT *, coalesce(receipt.id IS NOT NULL AND len(amounts) > 0
        AND list_count(amounts) = len(amounts) AND list_min(amounts) >= 0
        AND list_sum(amounts) = amount, false) AS detailed
    FROM debits
)
SELECT operation_id, bank_id, account_id, external_id, occurred_at, currency, mcc, category,
       item.title, item.amount, coalesce(item.purchase_class, 'Без класса') AS purchase_class,
       'receipt' AS source
FROM checked, UNNEST(receipt.items) AS positions(item) WHERE detailed
UNION ALL
SELECT operation_id, bank_id, account_id, external_id, occurred_at, currency, mcc, category,
       description, amount, coalesce(mcc_class, 'Без класса'),
       CASE WHEN receipt IS NULL THEN 'mcc_fallback' ELSE 'unreconciled' END
FROM checked WHERE NOT detailed;
