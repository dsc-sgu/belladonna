CREATE TABLE settlement_recognition_parts (
    book_id TEXT NOT NULL,
    settlement_allocation_id TEXT NOT NULL REFERENCES settlement_allocations(id),
    posting_id TEXT NOT NULL UNIQUE,
    currency_code TEXT NOT NULL,
    PRIMARY KEY (book_id, settlement_allocation_id, posting_id),
    FOREIGN KEY (posting_id, book_id, currency_code)
        REFERENCES postings(id, book_id, currency_code)
) STRICT;

CREATE INDEX settlement_recognition_parts_allocation
    ON settlement_recognition_parts(settlement_allocation_id, book_id);
