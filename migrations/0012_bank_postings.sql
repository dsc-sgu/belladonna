CREATE TABLE bank_account_mappings (
    book_id TEXT NOT NULL,
    bank_account_id TEXT NOT NULL REFERENCES bank_accounts(id),
    ledger_account_id TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    PRIMARY KEY (book_id, bank_account_id),
    FOREIGN KEY (ledger_account_id, book_id, currency_code)
        REFERENCES ledger_accounts(id, book_id, currency_code)
) STRICT;

CREATE UNIQUE INDEX postings_book_currency_identity ON postings(id, book_id, currency_code);

CREATE TABLE bank_posting_links (
    book_id TEXT NOT NULL,
    bank_entry_id TEXT NOT NULL REFERENCES bank_entries(id),
    posting_id TEXT NOT NULL UNIQUE,
    currency_code TEXT NOT NULL,
    PRIMARY KEY (book_id, bank_entry_id),
    FOREIGN KEY (posting_id, book_id, currency_code)
        REFERENCES postings(id, book_id, currency_code)
) STRICT;
