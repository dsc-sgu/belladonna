CREATE TABLE payment_advances (
    id TEXT PRIMARY KEY,
    payment_id TEXT NOT NULL,
    counterparty_id TEXT NOT NULL REFERENCES counterparties(id),
    currency_code TEXT NOT NULL,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    UNIQUE (id, currency_code),
    FOREIGN KEY (payment_id, currency_code) REFERENCES payments(id, currency_code)
) STRICT;

CREATE INDEX payment_advances_source ON payment_advances(payment_id);

CREATE TABLE advance_uses (
    id TEXT PRIMARY KEY,
    advance_id TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    obligation_id TEXT,
    refund_payment_id TEXT,
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    applied_on TEXT NOT NULL,
    CHECK ((obligation_id IS NOT NULL) <> (refund_payment_id IS NOT NULL)),
    FOREIGN KEY (advance_id, currency_code) REFERENCES payment_advances(id, currency_code),
    FOREIGN KEY (obligation_id, currency_code) REFERENCES obligations(id, currency_code),
    FOREIGN KEY (refund_payment_id, currency_code) REFERENCES payments(id, currency_code)
) STRICT;

CREATE INDEX advance_uses_reserve ON advance_uses(advance_id);
CREATE INDEX advance_uses_obligation ON advance_uses(obligation_id) WHERE obligation_id IS NOT NULL;
CREATE INDEX advance_uses_refund_payment ON advance_uses(refund_payment_id) WHERE refund_payment_id IS NOT NULL;
