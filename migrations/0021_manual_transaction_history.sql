CREATE TABLE manual_transaction_changes (
    book_id TEXT NOT NULL,
    original_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 1),
    currency_code TEXT NOT NULL,
    transaction_id TEXT UNIQUE,
    reversal_id TEXT NOT NULL UNIQUE,
    reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
    PRIMARY KEY (book_id, original_id, revision),
    FOREIGN KEY (original_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code),
    FOREIGN KEY (transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code),
    FOREIGN KEY (reversal_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code)
) STRICT;

CREATE VIEW changed_manual_transactions AS
SELECT original_id AS transaction_id FROM manual_transaction_changes
UNION ALL SELECT transaction_id FROM manual_transaction_changes WHERE transaction_id IS NOT NULL
UNION ALL SELECT reversal_id FROM manual_transaction_changes;
