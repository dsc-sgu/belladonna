CREATE TABLE bank_manual_match_decisions (
    book_id TEXT NOT NULL,
    bank_entry_id TEXT NOT NULL REFERENCES bank_entries(id),
    manual_transaction_id TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN ('separate', 'correct')),
    corrected_transaction_id TEXT UNIQUE,
    reversal_transaction_id TEXT UNIQUE,
    confirmed_at INTEGER NOT NULL,
    PRIMARY KEY (book_id, bank_entry_id, manual_transaction_id),
    CHECK ((decision = 'correct') = (corrected_transaction_id IS NOT NULL)),
    CHECK ((decision = 'correct') = (reversal_transaction_id IS NOT NULL)),
    FOREIGN KEY (manual_transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code),
    FOREIGN KEY (corrected_transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code),
    FOREIGN KEY (reversal_transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code)
) STRICT;

CREATE UNIQUE INDEX one_bank_correction_per_manual_transaction
    ON bank_manual_match_decisions(manual_transaction_id) WHERE decision = 'correct';

CREATE VIEW bank_manual_candidates AS
SELECT m.book_id, e.id AS bank_entry_id, e.currency_code,
       e.signed_amount_minor AS statement_signed_minor, e.accounting_date AS statement_date,
       t.id AS manual_transaction_id, t.accounting_date AS manual_date, t.description,
       p.id AS posting_id, p.account_id AS money_account_id, p.side,
       CASE p.side WHEN 'credit' THEN -p.amount_minor ELSE p.amount_minor END AS manual_signed_minor,
       counterpart.account_id AS counterpart_account_id
FROM bank_entries e
JOIN bank_account_mappings m ON m.bank_account_id = e.bank_account_id AND m.currency_code = e.currency_code
JOIN postings p ON p.account_id = m.ledger_account_id AND p.book_id = m.book_id
JOIN ledger_transactions t ON t.id = p.transaction_id AND t.transaction_kind = 'manual'
JOIN postings counterpart ON counterpart.transaction_id = t.id AND counterpart.id <> p.id
JOIN ledger_accounts a ON a.id = counterpart.account_id AND a.account_role IS NULL
WHERE p.side = CASE WHEN e.signed_amount_minor < 0 THEN 'credit' ELSE 'debit' END
  AND counterpart.side <> p.side AND counterpart.account_id <> p.account_id
  AND NOT EXISTS (SELECT 1 FROM bank_account_mappings other
                  WHERE other.book_id = m.book_id AND other.ledger_account_id = counterpart.account_id)
  AND NOT EXISTS (SELECT 1 FROM postings third
                  WHERE third.transaction_id = t.id AND third.id NOT IN (p.id, counterpart.id));

CREATE VIEW pending_bank_manual_matches AS
SELECT c.* FROM bank_manual_candidates c
WHERE NOT EXISTS (SELECT 1 FROM bank_posting_links l
                  WHERE l.book_id = c.book_id AND l.bank_entry_id = c.bank_entry_id)
  AND NOT EXISTS (SELECT 1 FROM bank_posting_links l WHERE l.posting_id = c.posting_id)
  AND NOT EXISTS (SELECT 1 FROM bank_manual_match_decisions d
                  WHERE d.book_id = c.book_id AND (
                    (d.bank_entry_id = c.bank_entry_id AND d.manual_transaction_id = c.manual_transaction_id)
                    OR (d.decision = 'correct' AND c.manual_transaction_id IN
                        (d.manual_transaction_id, d.reversal_transaction_id, d.corrected_transaction_id))))
  AND (c.manual_date = c.statement_date
       OR (c.manual_signed_minor = c.statement_signed_minor
           AND ABS(julianday(c.manual_date) - julianday(c.statement_date)) <= 3));
