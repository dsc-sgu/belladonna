-- Electronic payments are already maintained by migration 0007. For the
-- other methods use the same conservative wire contract: decimal rubles or
-- an explicit zero. A nonzero integer in an old archive has ambiguous units.
CREATE VIEW fns_additional_settlements AS
WITH methods(method, path) AS (VALUES
    ('cash', '$.cashTotalSum'), ('advance', '$.prepaidSum'),
    ('credit', '$.creditSum'), ('other', '$.provisionSum')
), wire AS (
    SELECT r.id AS receipt_id, method, CASE json_type(r.fiscal_json, path)
        WHEN 'text' THEN r.fiscal_json ->> path
        WHEN 'real' THEN r.fiscal_json -> path
        WHEN 'integer' THEN CASE WHEN r.fiscal_json ->> path = 0 THEN '0' END
    END AS amount
    FROM receipts r CROSS JOIN methods WHERE r.currency_code = 'RUB' AND r.fiscal_json IS NOT NULL
), parts AS (
    SELECT receipt_id, method, amount, substr(amount, 1, instr(amount, '.') - 1) AS whole,
           substr(amount, instr(amount, '.') + 1) AS fraction FROM wire
), amounts AS (
    SELECT receipt_id, method, CASE WHEN amount = '0' THEN '0'
        WHEN whole <> '' AND whole NOT GLOB '*[^0-9]*' AND length(fraction) BETWEEN 1 AND 2
             AND fraction NOT GLOB '*[^0-9]*'
        THEN coalesce(nullif(ltrim(whole || substr(fraction || '00', 1, 2), '0'), ''), '0') END AS digits
    FROM parts
)
SELECT receipt_id, method, CAST(digits AS INTEGER) AS amount_minor FROM amounts
WHERE CAST(CAST(digits AS INTEGER) AS TEXT) = digits;

INSERT INTO receipt_settlements(receipt_id, method, amount_minor) SELECT * FROM fns_additional_settlements;

CREATE TRIGGER insert_fns_additional_settlements AFTER INSERT ON receipts
WHEN NEW.fiscal_json IS NOT NULL
BEGIN
    INSERT INTO receipt_settlements(receipt_id, method, amount_minor)
    SELECT * FROM fns_additional_settlements WHERE receipt_id = NEW.id;
END;

CREATE TRIGGER refresh_fns_additional_settlements AFTER UPDATE OF fiscal_json, currency_code ON receipts
WHEN OLD.fiscal_json IS NOT NEW.fiscal_json OR OLD.currency_code IS NOT NEW.currency_code
BEGIN
    DELETE FROM receipt_settlements WHERE receipt_id = NEW.id AND method <> 'electronic';
    INSERT INTO receipt_settlements(receipt_id, method, amount_minor)
    SELECT * FROM fns_additional_settlements WHERE receipt_id = NEW.id;
END;
