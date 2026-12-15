use super::{Error, Operation, ReceiptId, Report, Result, database, input::Snapshot, report};
use duckdb::Connection;
use serde::Serialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const SNAPSHOT_PREFIX: &str = "snapshot-v3-";
const FILES: [&str; 5] = ["accounts", "assets", "operations", "prices", "receipts"];

#[derive(Serialize)]
struct StoredOperation<'a> {
    #[serde(flatten)]
    operation: &'a Operation,
    offset_seconds: i32,
    mcc_class: Option<&'a super::PurchaseClass>,
    receipt_id: Option<&'a ReceiptId>,
}

pub(super) fn current(data: &Path) -> Result<PathBuf> {
    let name = match fs::read_to_string(data.join("CURRENT")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::Invalid(
                "Нет мультиактивного снимка. Повторите import из исходных файлов",
            ));
        }
        result => result?,
    };
    if !name.starts_with("snapshot-")
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(Error::Invalid("Некорректный указатель снимка"));
    }
    Ok(data.join(name))
}

fn filename(path: &Path) -> Result<&str> {
    path.to_str()
        .filter(|name| !name.contains(['*', '?', '[']))
        .ok_or(Error::Invalid(
            "Для Parquet нужен путь UTF-8 без шаблонов поиска",
        ))
}

pub(super) fn open(dir: &Path) -> Result<Connection> {
    if !dir
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.starts_with(SNAPSHOT_PREFIX))
    {
        return Err(Error::Invalid(
            "Устаревший формат Parquet. Повторите import из исходных файлов",
        ));
    }
    let db = database()?;
    for table in FILES {
        let path = dir.join(format!("{table}.parquet"));
        db.execute(
            &format!("SET VARIABLE {table}_path = ?"),
            [filename(&path)?],
        )?;
        db.execute_batch(&format!("CREATE TEMP VIEW {table} AS SELECT * FROM read_parquet(getvariable('{table}_path'), hive_partitioning = false)"))?;
    }
    db.execute_batch(include_str!("views.sql"))?;
    Ok(db)
}

fn write(dir: &Path, snapshot: &Snapshot) -> Result<()> {
    let data = &snapshot.portfolio;
    let db = database()?;
    let rows: Vec<_> = data
        .operations
        .iter()
        .map(|operation| StoredOperation {
            operation,
            mcc_class: operation.mcc_class.as_ref(),
            receipt_id: operation.receipt_id.as_ref(),
            offset_seconds: operation.occurred_at.offset().local_minus_utc(),
        })
        .collect();
    let copy = |name: &str, sql: &str, json: String| -> Result<()> {
        let path = dir.join(format!("{name}.parquet"));
        db.execute(sql, [json.as_str(), filename(&path)?])?;
        fs::OpenOptions::new().write(true).open(path)?.sync_all()?;
        Ok(())
    };
    copy(
        "operations",
        include_str!("write.sql"),
        serde_json::to_string(&rows)?,
    )?;
    copy(
        "receipts",
        r#"COPY (SELECT r.* FROM UNNEST(from_json_strict($1, '[{
            "id":"VARCHAR", "local_date":"DATE", "local_time":"TIME",
            "time_zone":"VARCHAR", "occurred_at":"TIMESTAMPTZ", "operation_type":"UTINYINT",
            "total":"DECIMAL(38,18)", "electronic_amount":"DECIMAL(38,18)",
            "seller_name":"VARCHAR", "seller_inn":"VARCHAR",
            "retail_place":"VARCHAR", "retail_place_address":"VARCHAR",
            "items":[{"title":"VARCHAR", "amount":"DECIMAL(38,18)", "purchase_class":"VARCHAR"}]
        }]')) AS rows(r)) TO $2 (FORMAT PARQUET, COMPRESSION ZSTD)"#,
        serde_json::to_string(&snapshot.receipts)?,
    )?;
    copy(
        "accounts",
        r#"COPY (SELECT a.* FROM UNNEST(from_json_strict($1, '[{
        "id":"VARCHAR", "kind":"VARCHAR", "name":"VARCHAR", "bank_id":"VARCHAR", "number":"VARCHAR"
    }]')) AS rows(a)) TO $2 (FORMAT PARQUET, COMPRESSION ZSTD)"#,
        serde_json::to_string(&data.accounts)?,
    )?;
    copy(
        "assets",
        r#"COPY (SELECT a.* FROM UNNEST(from_json_strict($1, '[{
        "id":"VARCHAR", "kind":"VARCHAR", "name":"VARCHAR", "ticker":"VARCHAR"
    }]')) AS rows(a)) TO $2 (FORMAT PARQUET, COMPRESSION ZSTD)"#,
        serde_json::to_string(&data.assets)?,
    )?;
    copy(
        "prices",
        r#"COPY (SELECT p.* FROM UNNEST(from_json_strict($1, '[{
        "asset_id":"VARCHAR", "currency":"VARCHAR", "quoted_at":"TIMESTAMPTZ", "price":"DECIMAL(38,18)"
    }]')) AS rows(p)) TO $2 (FORMAT PARQUET, COMPRESSION ZSTD)"#,
        serde_json::to_string(&data.prices)?,
    )?;
    Ok(())
}

pub(super) fn publish(data: &Path, snapshot: &Snapshot) -> Result<Report> {
    let dir = tempfile::Builder::new()
        .prefix(SNAPSHOT_PREFIX)
        .tempdir_in(data)?;
    write(dir.path(), snapshot)?;
    let portfolio = &snapshot.portfolio;
    let summary = report(&open(dir.path())?)?;
    let movements: usize = portfolio
        .operations
        .iter()
        .map(|op| op.movements.len())
        .sum();
    if usize::try_from(summary.operations).ok() != Some(portfolio.operations.len())
        || usize::try_from(summary.movements).ok() != Some(movements)
        || usize::try_from(summary.total_receipts).ok() != Some(snapshot.receipts.len())
    {
        return Err(Error::Invalid(
            "Не все операции, движения или чеки записаны в Parquet",
        ));
    }
    // Открытые сеансы читают прежний комплект: публикация меняет только указатель.
    let mut marker = tempfile::NamedTempFile::new_in(data)?;
    let name = dir
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Error::Invalid("Некорректное имя каталога снимка"))?;
    marker.write_all(name.as_bytes())?;
    marker.as_file().sync_all()?;
    marker.persist(data.join("CURRENT")).map_err(|e| e.error)?;
    let _ = dir.keep();
    Ok(summary)
}
