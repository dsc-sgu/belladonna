CREATE TABLE bank_allocations (
    book_id TEXT NOT NULL,
    bank_entry_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    currency_code TEXT NOT NULL,
    transaction_id TEXT UNIQUE,
    confirmed_on TEXT NOT NULL,
    confirmed_at INTEGER NOT NULL,
    PRIMARY KEY (book_id, bank_entry_id, revision),
    UNIQUE (book_id, bank_entry_id, revision, currency_code),
    FOREIGN KEY (book_id, bank_entry_id) REFERENCES bank_posting_links(book_id, bank_entry_id),
    FOREIGN KEY (transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code)
) STRICT;

CREATE TABLE bank_allocation_parts (
    book_id TEXT NOT NULL,
    bank_entry_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    currency_code TEXT NOT NULL,
    account_id TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    PRIMARY KEY (book_id, bank_entry_id, revision, account_id),
    FOREIGN KEY (book_id, bank_entry_id, revision, currency_code)
        REFERENCES bank_allocations(book_id, bank_entry_id, revision, currency_code),
    FOREIGN KEY (account_id, book_id, currency_code)
        REFERENCES ledger_accounts(id, book_id, currency_code)
) STRICT;
