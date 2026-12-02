ALTER TABLE statement_entries ADD COLUMN posted_at_local TEXT;
ALTER TABLE bank_statements ADD COLUMN posting_times_indexed INTEGER NOT NULL DEFAULT 0
    CHECK (posting_times_indexed IN (0, 1));
CREATE INDEX bank_entries_statement_match
    ON bank_entries(accounting_date, currency_code, signed_amount_minor);
