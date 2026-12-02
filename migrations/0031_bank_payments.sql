CREATE UNIQUE INDEX bank_entries_currency_identity ON bank_entries(id, currency_code);

CREATE TABLE bank_payment_sources (
    bank_entry_id TEXT PRIMARY KEY,
    payment_id TEXT NOT NULL UNIQUE,
    currency_code TEXT NOT NULL,
    FOREIGN KEY (bank_entry_id, currency_code) REFERENCES bank_entries(id, currency_code),
    FOREIGN KEY (payment_id, currency_code) REFERENCES payments(id, currency_code)
) STRICT;

INSERT INTO payments(id, paid_on, direction, currency_code, amount_minor)
SELECT 'bank:' || id, accounting_date,
       CASE WHEN signed_amount_minor < 0 THEN 'outgoing' ELSE 'incoming' END,
       currency_code, ABS(signed_amount_minor)
FROM bank_entries;

INSERT INTO bank_payment_sources(bank_entry_id, payment_id, currency_code)
SELECT id, 'bank:' || id, currency_code FROM bank_entries;

CREATE TRIGGER register_imported_bank_payment AFTER INSERT ON bank_entries
BEGIN
    INSERT INTO payments(id, paid_on, direction, currency_code, amount_minor)
    VALUES ('bank:' || NEW.id, NEW.accounting_date,
            CASE WHEN NEW.signed_amount_minor < 0 THEN 'outgoing' ELSE 'incoming' END,
            NEW.currency_code, ABS(NEW.signed_amount_minor));
    INSERT INTO bank_payment_sources(bank_entry_id, payment_id, currency_code)
    VALUES (NEW.id, 'bank:' || NEW.id, NEW.currency_code);
END;

CREATE VIEW payment_amount_uses AS
SELECT payment_id, NULL AS book_id, 'settlement' AS use_kind, amount_minor
FROM settlement_allocations WHERE superseded_at IS NULL
UNION ALL
SELECT payment_id, book_id, 'manual_allocation', designated_minor FROM manual_payment_postings
UNION ALL
SELECT payment_id, NULL, 'advance', amount_minor FROM payment_advances
UNION ALL
SELECT refund_payment_id, NULL, 'advance_refund', amount_minor
FROM advance_uses WHERE refund_payment_id IS NOT NULL
UNION ALL
SELECT s.payment_id, u.book_id, u.use_kind, u.amount_minor
FROM bank_entry_amount_uses u JOIN bank_payment_sources s USING (bank_entry_id);
