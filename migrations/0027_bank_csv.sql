ALTER TABLE bank_entries ADD COLUMN mcc TEXT CHECK (mcc GLOB '[0-9][0-9][0-9][0-9]');
ALTER TABLE bank_entries ADD COLUMN bank_category TEXT CHECK (length(trim(bank_category)) > 0);

CREATE TABLE bank_csv_evidence (
    bank_entry_id TEXT NOT NULL REFERENCES bank_entries(id),
    source_record_id INTEGER NOT NULL REFERENCES source_records(id),
    PRIMARY KEY (bank_entry_id, source_record_id)
) STRICT;

CREATE INDEX statement_entries_source_entry ON statement_entries(entry_id, source_record_id);
