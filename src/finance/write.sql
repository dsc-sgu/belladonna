-- Приводим строковые десятичные значения напрямую к DECIMAL, минуя DOUBLE.
COPY (
    SELECT op.* FROM UNNEST(from_json_strict($1, '[{
        "id":"VARCHAR", "external_id":"VARCHAR",
        "occurred_at":"TIMESTAMPTZ", "offset_seconds":"INTEGER", "kind":"VARCHAR",
        "movements":[{"account_id":"VARCHAR", "asset_id":"VARCHAR",
                      "quantity":"DECIMAL(38,18)", "kind":"VARCHAR"}],
        "trade":{"id":"VARCHAR", "execution_price":"DECIMAL(38,18)",
                 "currency":"VARCHAR", "settlement_date":"DATE"},
        "description":"VARCHAR", "category":"VARCHAR", "bank_category":"VARCHAR",
        "mcc":"VARCHAR", "mcc_class":"VARCHAR",
        "receipt":{"id":"VARCHAR","items":[{
            "title":"VARCHAR", "amount":"DECIMAL(38,18)", "purchase_class":"VARCHAR"
        }]}
    }]')) AS rows(op)
    ORDER BY op.occurred_at, op.id
) TO $2 (FORMAT PARQUET, COMPRESSION ZSTD);
