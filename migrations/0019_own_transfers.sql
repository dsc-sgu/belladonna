CREATE TABLE own_transfers (
    book_id TEXT NOT NULL,
    outgoing_entry_id TEXT NOT NULL,
    incoming_entry_id TEXT,
    currency_code TEXT NOT NULL,
    transit_account_id TEXT NOT NULL,
    principal_minor INTEGER NOT NULL CHECK (principal_minor > 0),
    fee_account_id TEXT,
    fee_minor INTEGER NOT NULL CHECK (fee_minor >= 0),
    outgoing_transaction_id TEXT NOT NULL UNIQUE,
    incoming_transaction_id TEXT UNIQUE,
    PRIMARY KEY (book_id, outgoing_entry_id),
    UNIQUE (book_id, incoming_entry_id),
    CHECK ((fee_minor = 0) = (fee_account_id IS NULL)),
    CHECK ((incoming_entry_id IS NULL) = (incoming_transaction_id IS NULL)),
    CHECK (incoming_entry_id IS NULL OR outgoing_entry_id <> incoming_entry_id),
    FOREIGN KEY (book_id, outgoing_entry_id) REFERENCES bank_posting_links(book_id, bank_entry_id),
    FOREIGN KEY (book_id, incoming_entry_id) REFERENCES bank_posting_links(book_id, bank_entry_id),
    FOREIGN KEY (transit_account_id, book_id, currency_code)
        REFERENCES ledger_accounts(id, book_id, currency_code),
    FOREIGN KEY (fee_account_id, book_id, currency_code)
        REFERENCES ledger_accounts(id, book_id, currency_code),
    FOREIGN KEY (outgoing_transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code),
    FOREIGN KEY (incoming_transaction_id, book_id, currency_code)
        REFERENCES ledger_transactions(id, book_id, currency_code)
) STRICT;

CREATE VIEW bank_entry_amount_uses AS
SELECT p.book_id, p.bank_entry_id, 'allocation' AS use_kind, SUM(p.amount_minor) AS amount_minor
FROM bank_allocation_parts p
WHERE p.revision = (
    SELECT MAX(revision) FROM bank_allocations a WHERE a.book_id = p.book_id AND a.bank_entry_id = p.bank_entry_id
)
GROUP BY p.book_id, p.bank_entry_id
UNION ALL
SELECT book_id, bank_entry_id, 'refund', SUM(amount_minor)
FROM bank_refund_parts GROUP BY book_id, bank_entry_id
UNION ALL
SELECT book_id, outgoing_entry_id, 'transfer', principal_minor + fee_minor FROM own_transfers
UNION ALL
SELECT book_id, incoming_entry_id, 'transfer', principal_minor FROM own_transfers WHERE incoming_entry_id IS NOT NULL;
