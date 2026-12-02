CREATE TABLE payment_aliases (
    alias_id TEXT PRIMARY KEY REFERENCES payments(id),
    payment_id TEXT NOT NULL REFERENCES payments(id),
    confirmed_at INTEGER NOT NULL,
    CHECK (alias_id <> payment_id)
) STRICT;

CREATE VIEW bank_payment_review_versions AS
SELECT s.bank_entry_id, m.transaction_id, m.payment_id AS manual_payment_id,
       p.revision AS manual_payment_revision, b.revision AS bank_payment_revision
FROM bank_manual_candidates c
JOIN manual_payment_postings m ON m.transaction_id = c.manual_transaction_id
JOIN payments p ON p.id = m.payment_id
JOIN bank_payment_sources s ON s.bank_entry_id = c.bank_entry_id
JOIN payments b ON b.id = s.payment_id;
