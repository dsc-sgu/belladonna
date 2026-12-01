ALTER TABLE receipts ADD COLUMN currency_code TEXT
    CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]');
ALTER TABLE receipts ADD COLUMN electronic_amount_minor INTEGER
    CHECK (electronic_amount_minor >= 0);
ALTER TABLE expenses ADD COLUMN currency_code TEXT
    CHECK (currency_code GLOB '[A-Z][A-Z][A-Z]');

-- The FNS import contracts denominate their sums in rubles. An archived duplicate
-- can lose its binding during a merge, but keeps its original source records.
UPDATE receipts AS receipt
SET currency_code = 'RUB'
WHERE EXISTS (
    SELECT 1 FROM entity_bindings AS binding
    JOIN connections AS connection ON connection.id = binding.connection_id
    WHERE binding.entity_id = receipt.id AND connection.provider_key = 'fns'
) OR EXISTS (
    SELECT 1 FROM source_entity_links AS link
    JOIN source_records AS source ON source.id = link.source_record_id
    JOIN connections AS connection ON connection.id = source.connection_id
    WHERE link.entity_id = receipt.id AND connection.provider_key = 'fns'
      AND source.record_kind IN ('receipt_header', 'receipt_detail')
);

UPDATE expenses
SET currency_code = (SELECT currency_code FROM receipts WHERE id = expenses.receipt_id)
WHERE origin_kind = 'receipt_item';

-- Extract exact decimal rubles from the archived detail. A nonzero integer alone
-- can be rubles or kopecks, depending on the producer of a legacy archive.
WITH wire AS (
    SELECT id, CASE json_type(fiscal_json, '$.ecashTotalSum')
        WHEN 'text' THEN fiscal_json ->> '$.ecashTotalSum'
        WHEN 'real' THEN fiscal_json -> '$.ecashTotalSum'
        WHEN 'integer' THEN CASE WHEN fiscal_json ->> '$.ecashTotalSum' = 0 THEN '0' END
    END AS amount
    FROM receipts WHERE currency_code = 'RUB' AND fiscal_json IS NOT NULL
), parts AS (
    SELECT id, amount, substr(amount, 1, instr(amount, '.') - 1) AS whole,
           substr(amount, instr(amount, '.') + 1) AS fraction
    FROM wire
), decimal_minor AS (
    SELECT id, ltrim(whole || substr(fraction || '00', 1, 2), '0') AS digits
    FROM parts
    WHERE whole <> '' AND whole NOT GLOB '*[^0-9]*'
      AND length(fraction) BETWEEN 1 AND 2 AND fraction NOT GLOB '*[^0-9]*'
)
UPDATE receipts AS receipt
SET electronic_amount_minor = (
    SELECT CASE
        WHEN digits = '' THEN 0
        WHEN CAST(CAST(digits AS INTEGER) AS TEXT) = digits THEN CAST(digits AS INTEGER)
    END
    FROM decimal_minor WHERE id = receipt.id
)
WHERE currency_code = 'RUB';

UPDATE receipts
SET electronic_amount_minor = 0
WHERE currency_code = 'RUB' AND json_type(fiscal_json, '$.ecashTotalSum') IN ('integer', 'text')
  AND fiscal_json ->> '$.ecashTotalSum' IN (0, '0');
