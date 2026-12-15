-- Явная схема даже когда во всей выгрузке нет ни одного чека или MCC.
COPY (
    SELECT op.* FROM UNNEST(from_json_strict($1, '[{
        "bank_id":"VARCHAR", "account_id":"VARCHAR", "external_id":"VARCHAR",
        "occurred_at":"TIMESTAMPTZ", "offset_seconds":"INTEGER",
        "amount_minor":"BIGINT", "currency":"VARCHAR", "kind":"VARCHAR",
        "description":"VARCHAR", "category":"VARCHAR", "bank_category":"VARCHAR",
        "mcc":"VARCHAR", "mcc_class":"VARCHAR",
        "receipt":{"id":"VARCHAR","items":[{
            "title":"VARCHAR", "amount_minor":"BIGINT", "purchase_class":"VARCHAR"
        }]}
    }]')) AS rows(op)
    ORDER BY op.occurred_at, op.bank_id, op.account_id, op.external_id
) TO $2 (FORMAT PARQUET, COMPRESSION ZSTD);
