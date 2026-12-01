CREATE TABLE bank_cards (
    id TEXT PRIMARY KEY,
    bank_account_id TEXT NOT NULL REFERENCES bank_accounts(id),
    external_card_key TEXT CHECK (length(trim(external_card_key)) > 0),
    display_name TEXT CHECK (length(trim(display_name)) > 0),
    last_four TEXT CHECK (last_four GLOB '[0-9][0-9][0-9][0-9]'),
    expires_in_month TEXT CHECK (
        expires_in_month GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]'
        AND substr(expires_in_month, 6, 2) BETWEEN '01' AND '12'
    ),
    status TEXT NOT NULL CHECK (status IN ('unknown', 'active', 'closed')),
    replaces_card_id TEXT UNIQUE,
    UNIQUE (bank_account_id, external_card_key),
    UNIQUE (id, bank_account_id),
    FOREIGN KEY (replaces_card_id, bank_account_id) REFERENCES bank_cards(id, bank_account_id),
    CHECK (replaces_card_id IS NULL OR replaces_card_id <> id)
) STRICT;

CREATE UNIQUE INDEX bank_entries_account_identity ON bank_entries(id, bank_account_id);

CREATE TABLE bank_entry_card_links (
    bank_entry_id TEXT PRIMARY KEY,
    bank_account_id TEXT NOT NULL,
    bank_card_id TEXT NOT NULL,
    card_origin TEXT NOT NULL CHECK (card_origin IN ('bank', 'manual')),
    FOREIGN KEY (bank_entry_id, bank_account_id) REFERENCES bank_entries(id, bank_account_id),
    FOREIGN KEY (bank_card_id, bank_account_id) REFERENCES bank_cards(id, bank_account_id)
) STRICT;

CREATE INDEX bank_entry_card_links_card ON bank_entry_card_links(bank_card_id);
