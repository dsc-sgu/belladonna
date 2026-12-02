CREATE TABLE advance_reserve_postings (
    advance_id TEXT PRIMARY KEY,
    book_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    transaction_id TEXT NOT NULL UNIQUE,
    currency_code TEXT NOT NULL,
    FOREIGN KEY (advance_id, currency_code) REFERENCES payment_advances(id, currency_code),
    FOREIGN KEY (account_id, book_id, currency_code) REFERENCES ledger_accounts(id, book_id, currency_code),
    FOREIGN KEY (transaction_id, book_id, currency_code) REFERENCES ledger_transactions(id, book_id, currency_code)
) STRICT;

ALTER TABLE advance_uses ADD COLUMN transaction_id TEXT REFERENCES ledger_transactions(id);
CREATE UNIQUE INDEX advance_use_posting ON advance_uses(transaction_id) WHERE transaction_id IS NOT NULL;
