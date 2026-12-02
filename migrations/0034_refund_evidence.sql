ALTER TABLE bank_refunds ADD COLUMN refund_document_id TEXT REFERENCES receipts(id);
ALTER TABLE bank_refunds ADD COLUMN original_purchase_id TEXT REFERENCES purchases(id);

CREATE INDEX bank_refunds_document ON bank_refunds(refund_document_id) WHERE refund_document_id IS NOT NULL;
CREATE INDEX bank_refunds_purchase ON bank_refunds(original_purchase_id) WHERE original_purchase_id IS NOT NULL;
