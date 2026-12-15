WITH latest AS (
    SELECT asset_id, price, quoted_at
    FROM prices
    WHERE currency = $1 AND quoted_at <= $2::TIMESTAMPTZ
    QUALIFY row_number() OVER (PARTITION BY asset_id ORDER BY quoted_at DESC) = 1
)
SELECT p.account_id, p.asset_id, p.quantity::VARCHAR,
       CASE WHEN p.asset_id = $1 AND a.kind = 'currency' THEN '1' ELSE q.price::VARCHAR END,
       epoch_us(q.quoted_at)
FROM positions_at($2::TIMESTAMPTZ) p
JOIN assets a ON p.asset_id = a.id
LEFT JOIN latest q ON q.asset_id = p.asset_id
ORDER BY p.account_id, p.asset_id;
