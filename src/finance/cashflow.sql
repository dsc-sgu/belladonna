-- Роль движения важнее вида операции: налог с дивидендов и комиссия сделки
-- учитываются отдельно, покупка самой бумаги не является расходом.
WITH classified AS (
    SELECT currency, quantity,
        CASE
            WHEN movement_kind = 'tax' THEN 'tax'
            WHEN movement_kind = 'commission' OR kind = 'fee' THEN 'fee'
            WHEN kind IN ('income', 'interest', 'coupon', 'dividend') THEN 'income'
            ELSE kind
        END AS bucket
    FROM movements
    WHERE currency IS NOT NULL AND local_date BETWEEN $1::DATE AND $2::DATE
), totals AS (
    SELECT currency,
        sum(IF(bucket = 'income', quantity, 0)) AS income,
        sum(IF(bucket = 'purchase', -quantity, 0)) AS purchases,
        sum(IF(bucket = 'refund', quantity, 0)) AS refunds,
        sum(IF(bucket = 'fee', -quantity, 0)) AS fees,
        sum(IF(bucket = 'tax', -quantity, 0)) AS taxes,
        sum(IF(bucket = 'transfer' AND quantity > 0, quantity, 0)) AS transfers_in,
        sum(IF(bucket = 'transfer' AND quantity < 0, -quantity, 0)) AS transfers_out,
        sum(IF(bucket = 'other' AND quantity < 0, -quantity, 0)) AS unclassified_out
    FROM classified GROUP BY currency
), net AS (
    SELECT *, purchases - refunds + fees + taxes AS expenses FROM totals
)
SELECT currency, income::VARCHAR, purchases::VARCHAR, refunds::VARCHAR,
       fees::VARCHAR, taxes::VARCHAR, expenses::VARCHAR, (income - expenses)::VARCHAR,
       transfers_in::VARCHAR, transfers_out::VARCHAR, unclassified_out::VARCHAR
FROM net ORDER BY currency;
