-- В одном OFX может быть несколько счетов с разными периодами выписки.
CREATE TABLE bank_statement_sections (
    id INTEGER PRIMARY KEY,
    statement_id TEXT NOT NULL REFERENCES bank_statements(id),
    bank_account_id TEXT NOT NULL REFERENCES bank_accounts(id),
    account_type TEXT,
    currency_code TEXT NOT NULL,
    starts_at TEXT,
    ends_at TEXT
) STRICT;
CREATE INDEX bank_statement_sections_statement ON bank_statement_sections(statement_id);

-- Бонусы без денежного движения не порождают bank_entries и payments.
CREATE TABLE bank_statement_bonuses (
    section_id INTEGER NOT NULL REFERENCES bank_statement_sections(id),
    source_record_id INTEGER NOT NULL REFERENCES source_records(id),
    PRIMARY KEY (section_id, source_record_id)
) STRICT;
