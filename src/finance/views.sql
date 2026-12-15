CREATE TEMP VIEW movements AS
SELECT * FROM read_parquet(getvariable('snapshot'), hive_partitioning = false);

CREATE TEMP VIEW purchases AS
WITH debits AS (
    SELECT *, list_transform(receipt.items, lambda i: i.amount_minor) AS amounts
    FROM movements WHERE amount_minor < 0 AND kind = 'purchase'
), checked AS (
    SELECT *, coalesce(receipt.id IS NOT NULL AND len(amounts) > 0
        AND list_count(amounts) = len(amounts) AND list_min(amounts) >= 0
        AND list_sum(amounts) = -amount_minor, false) AS detailed
    FROM debits
)
SELECT bank_id, account_id, external_id, occurred_at, currency, mcc, category,
       item.title, item.amount_minor, coalesce(item.purchase_class, 'Без класса') AS purchase_class,
       'receipt' AS source
FROM checked, UNNEST(receipt.items) AS positions(item) WHERE detailed
UNION ALL
SELECT bank_id, account_id, external_id, occurred_at, currency, mcc, category,
       description, -amount_minor, coalesce(mcc_class, 'Без класса'),
       CASE WHEN receipt IS NULL THEN 'mcc_fallback' ELSE 'unreconciled' END
FROM checked WHERE NOT detailed;
