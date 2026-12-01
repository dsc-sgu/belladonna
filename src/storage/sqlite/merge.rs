use super::{new_id, timestamp};
use crate::{Error, Result};
use sqlx::{Sqlite, Transaction};

pub(super) async fn receipts(
    tx: &mut Transaction<'_, Sqlite>,
    canonical: &str,
    duplicate: &str,
) -> Result<()> {
    let confirmed: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM receipt_fiscal_ids WHERE receipt_id = ?)")
            .bind(duplicate)
            .fetch_one(&mut **tx)
            .await?;
    if confirmed {
        return Err(Error::Invalid(
            "Фискальные реквизиты противоречат сохранённому чеку",
        ));
    }
    let adopted = sqlx::query(
        "UPDATE receipts AS main SET
             (fiscal_json, detail_state, item_total_cents, fiscal_operation, reported_total_cents, occurred_at,
              currency_code, electronic_amount_minor) =
             (SELECT fiscal_json, detail_state, item_total_cents, fiscal_operation, reported_total_cents, occurred_at,
                     currency_code, electronic_amount_minor
              FROM receipts WHERE id = ?)
         WHERE main.id = ? AND main.fiscal_json IS NULL
           AND EXISTS(SELECT 1 FROM receipts WHERE id = ? AND fiscal_json IS NOT NULL)",
    )
    .bind(duplicate)
    .bind(canonical)
    .bind(duplicate)
    .execute(&mut **tx)
    .await?
    .rows_affected() != 0;
    if adopted {
        sqlx::query("UPDATE expenses SET receipt_id = ? WHERE receipt_id = ?")
            .bind(canonical)
            .bind(duplicate)
            .execute(&mut **tx)
            .await?;
    } else {
        merge_positions(tx, canonical, duplicate).await?;
    }

    merge_entity(tx, canonical, duplicate).await
}

async fn merge_positions(
    tx: &mut Transaction<'_, Sqlite>,
    canonical: &str,
    duplicate: &str,
) -> Result<()> {
    let positions: Vec<(String, Option<String>)> = sqlx::query_as(
        "WITH positions AS (
             SELECT ex.id, ex.receipt_id, ex.title, ex.amount_cents,
                    ROW_NUMBER() OVER (PARTITION BY receipt_id, title, amount_cents ORDER BY receipt_position, ex.id) AS occurrence
             FROM expenses ex JOIN entities e ON e.id = ex.id
             WHERE ex.receipt_id IN (?, ?) AND e.archived_at IS NULL
         )
         SELECT d.id, c.id FROM positions d LEFT JOIN positions c
           ON c.receipt_id = ? AND c.title = d.title AND c.amount_cents = d.amount_cents AND c.occurrence = d.occurrence
         WHERE d.receipt_id = ?",
    ).bind(canonical).bind(duplicate).bind(canonical).bind(duplicate).fetch_all(&mut **tx).await?;
    for (old, main) in positions {
        if let Some(main) = main {
            merge_user_fields(tx, &main, &old).await?;
            sqlx::query("UPDATE OR IGNORE expense_matches SET receipt_item_id = ? WHERE receipt_item_id = ?")
                .bind(&main).bind(&old).execute(&mut **tx).await?;
            merge_entity(tx, &main, &old).await?;
        } else {
            sqlx::query("UPDATE entities SET archived_at = ? WHERE id = ?")
                .bind(timestamp())
                .bind(&old)
                .execute(&mut **tx)
                .await?;
            sqlx::query("INSERT INTO change_log(operation, entity_id, recorded_at, payload_json) VALUES ('archive', ?, ?, '{}')")
                .bind(&old).bind(timestamp()).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

async fn merge_user_fields(
    tx: &mut Transaction<'_, Sqlite>,
    canonical: &str,
    duplicate: &str,
) -> Result<()> {
    for (field, column) in [("note", "note"), ("category", "category_id")] {
        let query = format!(
            "INSERT INTO entity_field_conflicts(id, canonical_entity_id, conflicting_entity_id,
                  field_key, canonical_value_json, conflicting_value_json, detected_at)
             SELECT ?, c.id, d.id, ?, json_quote(c.{column}), json_quote(d.{column}), ?
             FROM expenses c, expenses d
             WHERE c.id = ? AND d.id = ? AND c.{column} <> d.{column}"
        );
        sqlx::query(&query)
            .bind(new_id())
            .bind(field)
            .bind(timestamp())
            .bind(canonical)
            .bind(duplicate)
            .execute(&mut **tx)
            .await?;
    }
    sqlx::query(
        "UPDATE expenses SET
             category_id = COALESCE(category_id, (SELECT category_id FROM expenses WHERE id = ?)),
             note = COALESCE(note, (SELECT note FROM expenses WHERE id = ?))
         WHERE id = ?",
    )
    .bind(duplicate)
    .bind(duplicate)
    .bind(canonical)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn merge_entity(
    tx: &mut Transaction<'_, Sqlite>,
    canonical: &str,
    duplicate: &str,
) -> Result<()> {
    sqlx::query("UPDATE entity_bindings SET entity_id = ? WHERE entity_id = ?")
        .bind(canonical)
        .bind(duplicate)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO source_entity_links(source_record_id, entity_id)
         SELECT source_record_id, ? FROM source_entity_links WHERE entity_id = ?
         ON CONFLICT DO NOTHING",
    )
    .bind(canonical)
    .bind(duplicate)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO entity_field_owners(entity_id, field_key, connection_id)
         SELECT ?, field_key, connection_id FROM entity_field_owners WHERE entity_id = ?
         ON CONFLICT DO NOTHING",
    )
    .bind(canonical)
    .bind(duplicate)
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE entities SET archived_at = ?, merged_into_id = ? WHERE id = ?")
        .bind(timestamp())
        .bind(canonical)
        .bind(duplicate)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO change_log(operation, entity_id, recorded_at, payload_json)
         VALUES ('merge', ?, ?, json_object('merged_into_id', ?))",
    )
    .bind(duplicate)
    .bind(timestamp())
    .bind(canonical)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
