CREATE TEMP VIEW movements AS
SELECT op.id AS operation_id, op.external_id, op.occurred_at, op.offset_seconds,
       (make_timestamp(epoch_us(op.occurred_at)) + op.offset_seconds * INTERVAL 1 SECOND)::DATE AS local_date,
       op.kind, op.description, op.category, op.bank_category, op.mcc, op.mcc_class,
       a.bank_id, m.account_id, m.asset_id, m.quantity, m.kind AS movement_kind,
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
SELECT r.operation_id, r.id AS receipt_id, positions.ordinality AS position, item.*
FROM receipts r, UNNEST(r.items) WITH ORDINALITY AS positions(item, ordinality);

CREATE TEMP VIEW receipt_settlements AS
SELECT id AS receipt_id, method, amount
FROM receipts UNPIVOT (amount FOR method IN (
    electronic_amount AS electronic, cash_amount AS cash, advance_amount AS advance,
    credit_amount AS credit, other_amount AS other
));

CREATE TEMP VIEW purchase_debits AS
SELECT m.*, -m.quantity AS amount
FROM movements m
WHERE m.kind = 'purchase' AND m.movement_kind = 'principal' AND m.quantity < 0;

CREATE TEMP VIEW purchase_receipts AS
SELECT r.operation_id, r.id AS receipt_id, r.prepayment_id,
       ret.id AS refund_receipt_id, ret.operation_id AS refund_operation_id,
       (epoch_us(r.occurred_at) - epoch_us(op.occurred_at)) // 1000000 AS delta_seconds
FROM receipts r JOIN operations op ON op.id = r.operation_id
LEFT JOIN receipts ret ON ret.refund_of_id = r.id
WHERE r.operation_type = 1;

CREATE TEMP VIEW purchases AS
WITH details AS (
    -- Оба документа видны в purchase_receipts, но детали берём только из окончательного.
    SELECT r.operation_id, r.total, r.items, list_transform(r.items, lambda i: i.amount) AS amounts
    FROM receipts r ANTI JOIN receipts final ON final.prepayment_id = r.id
    WHERE r.operation_type = 1 AND r.operation_id IS NOT NULL
), groups AS (
    -- Ошибки детализации в разных чеках не должны компенсировать друг друга.
    SELECT operation_id, sum(total) AS total, flatten(list(items)) AS items,
           bool_and(coalesce(len(amounts) > 0 AND list_count(amounts) = len(amounts)
               AND list_min(amounts) >= 0 AND list_sum(amounts) = total, false)) AS valid
    FROM details GROUP BY operation_id
), checked AS (
    SELECT d.*, g.items, g.total IS NOT NULL AS has_receipt,
           coalesce(g.valid AND g.total = d.amount, false) AS detailed
    FROM purchase_debits d LEFT JOIN groups g USING (operation_id)
)
SELECT operation_id, bank_id, account_id, external_id, occurred_at, currency, mcc, category,
       item.title, item.amount, coalesce(item.purchase_class, 'Без класса') AS purchase_class,
       'receipt' AS source
FROM checked, UNNEST(items) AS positions(item) WHERE detailed
UNION ALL
SELECT operation_id, bank_id, account_id, external_id, occurred_at, currency, mcc, category,
       description, amount, coalesce(mcc_class, 'Без класса'),
       CASE WHEN has_receipt THEN 'unreconciled' ELSE 'mcc_fallback' END
FROM checked WHERE NOT detailed;
