CREATE TABLE payment_funding_sources (
    payment_id TEXT PRIMARY KEY REFERENCES payments(id),
    kind TEXT NOT NULL CHECK (kind IN ('cash', 'wallet', 'bank', 'third_party')),
    wallet_name TEXT CHECK (length(trim(wallet_name)) > 0),
    bank_account_id TEXT REFERENCES bank_accounts(id),
    counterparty_id TEXT REFERENCES counterparties(id),
    CHECK ((kind = 'wallet') = (wallet_name IS NOT NULL)),
    CHECK ((kind = 'bank') = (bank_account_id IS NOT NULL)),
    CHECK ((kind = 'third_party') = (counterparty_id IS NOT NULL))
) STRICT;

CREATE TABLE manual_payment_postings (
    payment_id TEXT PRIMARY KEY,
    book_id TEXT NOT NULL,
    transaction_id TEXT NOT NULL UNIQUE,
    currency_code TEXT NOT NULL,
    designated_minor INTEGER NOT NULL CHECK (designated_minor >= 0),
    FOREIGN KEY (payment_id, currency_code) REFERENCES payments(id, currency_code),
    FOREIGN KEY (transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code)
) STRICT;
