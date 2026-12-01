CREATE TABLE books (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    currency_code TEXT NOT NULL DEFAULT 'RUB' CHECK (currency_code = 'RUB'),
    recognition_policy TEXT NOT NULL DEFAULT 'cash' CHECK (recognition_policy = 'cash'),
    UNIQUE (id, currency_code)
) STRICT;

CREATE TABLE ledger_accounts (
    id TEXT PRIMARY KEY,
    book_id TEXT NOT NULL,
    currency_code TEXT NOT NULL DEFAULT 'RUB',
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    accounting_start_date TEXT,
    opening_transaction_id TEXT UNIQUE,
    account_type TEXT NOT NULL CHECK (account_type IN ('asset', 'liability', 'equity', 'income', 'expense')),
    account_role TEXT CHECK (account_role IN ('unallocated', 'opening_balance', 'money_in_transit')),
    archived_at INTEGER,
    UNIQUE (id, book_id, currency_code),
    UNIQUE (book_id, account_role),
    FOREIGN KEY (book_id, currency_code) REFERENCES books(id, currency_code),
    FOREIGN KEY (opening_transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code)
) STRICT;

CREATE TABLE ledger_transactions (
    id TEXT PRIMARY KEY,
    book_id TEXT NOT NULL,
    currency_code TEXT NOT NULL DEFAULT 'RUB',
    accounting_date TEXT NOT NULL,
    transaction_kind TEXT NOT NULL CHECK (transaction_kind IN ('opening_balance', 'bank_movement', 'manual')),
    description TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    recorded_at INTEGER NOT NULL,
    UNIQUE (id, book_id, currency_code),
    FOREIGN KEY (book_id, currency_code) REFERENCES books(id, currency_code)
) STRICT;

CREATE INDEX ledger_transactions_book_date ON ledger_transactions(book_id, accounting_date, id);

CREATE TABLE postings (
    id TEXT PRIMARY KEY,
    book_id TEXT NOT NULL,
    currency_code TEXT NOT NULL DEFAULT 'RUB',
    transaction_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    line_no INTEGER NOT NULL CHECK (line_no >= 0),
    side TEXT NOT NULL CHECK (side IN ('debit', 'credit')),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    UNIQUE (transaction_id, line_no),
    FOREIGN KEY (transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code),
    FOREIGN KEY (account_id, book_id, currency_code)
        REFERENCES ledger_accounts(id, book_id, currency_code)
) STRICT;

CREATE INDEX postings_account ON postings(account_id, transaction_id);
