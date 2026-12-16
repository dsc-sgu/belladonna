COPY (
    SELECT r.* FROM UNNEST(from_json_strict($1, '[{
        "id":"VARCHAR", "operation_id":"VARCHAR", "prepayment_id":"VARCHAR", "refund_of_id":"VARCHAR",
        "local_date":"DATE", "local_time":"TIME",
        "time_zone":"VARCHAR", "occurred_at":"TIMESTAMPTZ", "operation_type":"UTINYINT",
        "fiscal_drive_number":"VARCHAR", "fiscal_document_number":"UBIGINT",
        "correction_type":"UTINYINT", "correction_document_date":"VARCHAR",
        "total":"DECIMAL(38,18)", "electronic_amount":"DECIMAL(38,18)",
        "cash_amount":"DECIMAL(38,18)", "advance_amount":"DECIMAL(38,18)",
        "credit_amount":"DECIMAL(38,18)", "other_amount":"DECIMAL(38,18)",
        "seller_name":"VARCHAR", "seller_inn":"VARCHAR",
        "retail_place":"VARCHAR", "retail_place_address":"VARCHAR",
        "items":[{
            "title":"VARCHAR", "amount":"DECIMAL(38,18)", "purchase_class":"VARCHAR",
            "quantity":"DECIMAL(38,18)", "unit_price":"DECIMAL(38,18)", "unit":"VARCHAR",
            "quantity_measure_code":"USMALLINT", "payment_type_code":"UTINYINT",
            "product_type_code":"UTINYINT", "supplier_inn":"VARCHAR", "supplier_name":"VARCHAR",
            "gtin":"VARCHAR", "vat_code":"UTINYINT", "vat_amount":"DECIMAL(38,18)"
        }]
    }]')) AS rows(r)
) TO $2 (FORMAT PARQUET, COMPRESSION ZSTD);
