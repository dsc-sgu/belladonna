DROP TRIGGER register_imported_bank_payment;
DROP VIEW pending_bank_manual_matches;
DROP VIEW bank_manual_candidates;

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
                  WHERE third.transaction_id = t.id AND third.id NOT IN (p.id, counterpart.id))
  AND NOT EXISTS (SELECT 1 FROM manual_payment_postings m WHERE m.transaction_id = t.id)
UNION ALL
SELECT m.book_id, e.id, e.currency_code, e.signed_amount_minor, e.accounting_date,
       t.id, s.paid_on, t.description, p.id, p.account_id, p.side,
       CASE s.direction WHEN 'outgoing' THEN -s.amount_minor ELSE s.amount_minor END,
       counterpart.account_id
FROM payment_funding_sources f
JOIN payments s ON s.id = f.payment_id
JOIN manual_payment_postings m ON m.payment_id = s.id
JOIN ledger_transactions t ON t.id = m.transaction_id
JOIN bank_account_mappings a ON a.book_id = m.book_id
     AND a.bank_account_id = f.bank_account_id AND a.currency_code = m.currency_code
JOIN postings p ON p.transaction_id = t.id AND p.line_no = 0 AND p.account_id = a.ledger_account_id
JOIN postings counterpart ON counterpart.transaction_id = t.id AND counterpart.line_no = 1
JOIN bank_entries e ON e.bank_account_id = f.bank_account_id AND e.currency_code = m.currency_code
     AND ((e.signed_amount_minor < 0 AND s.direction = 'outgoing')
          OR (e.signed_amount_minor > 0 AND s.direction = 'incoming'))
WHERE f.kind = 'bank';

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

CREATE VIEW registered_bank_payment_matches AS
SELECT m.payment_id, c.bank_entry_id, c.book_id, c.currency_code,
       c.manual_transaction_id AS transaction_id, c.posting_id
FROM pending_bank_manual_matches c
JOIN manual_payment_postings m ON m.transaction_id = c.manual_transaction_id
WHERE c.manual_date = c.statement_date AND c.manual_signed_minor = c.statement_signed_minor
  AND NOT EXISTS (SELECT 1 FROM bank_payment_sources l WHERE l.payment_id = m.payment_id)
  AND NOT EXISTS (SELECT 1 FROM changed_manual_transactions t WHERE t.transaction_id = m.transaction_id);
