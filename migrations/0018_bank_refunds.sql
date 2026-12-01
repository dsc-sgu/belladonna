CREATE TABLE bank_refunds (
    book_id TEXT NOT NULL,
    bank_entry_id TEXT NOT NULL,
    original_bank_entry_id TEXT,
    transaction_id TEXT NOT NULL UNIQUE,
    currency_code TEXT NOT NULL,
    PRIMARY KEY (book_id, bank_entry_id),
    UNIQUE (book_id, bank_entry_id, currency_code),
    FOREIGN KEY (book_id, bank_entry_id) REFERENCES bank_posting_links(book_id, bank_entry_id),
    FOREIGN KEY (book_id, original_bank_entry_id) REFERENCES bank_posting_links(book_id, bank_entry_id),
    FOREIGN KEY (transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code)
) STRICT;

CREATE INDEX bank_refunds_original ON bank_refunds(book_id, original_bank_entry_id);

CREATE TABLE bank_refund_parts (
    book_id TEXT NOT NULL,
    bank_entry_id TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    account_id TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    PRIMARY KEY (book_id, bank_entry_id, account_id),
    FOREIGN KEY (book_id, bank_entry_id, currency_code)
        REFERENCES bank_refunds(book_id, bank_entry_id, currency_code),
    FOREIGN KEY (account_id, book_id, currency_code)
        REFERENCES ledger_accounts(id, book_id, currency_code)
) STRICT;
