use super::{decimal_rubles, fiscal_number};
use crate::application::{ReceiptFiscalView, ReceiptItemFiscalView, ReceiptItemView};
use serde_json::Value;

// Only expose the fields needed for an accounting document; the archived JSON
// can also contain buyer contacts, supplier phones and individual marking codes.
pub(crate) fn document_fields(
    detail: Option<&Value>,
    header: Option<&Value>,
    items: &mut [ReceiptItemView],
) -> ReceiptFiscalView {
    let detail = detail.unwrap_or(&Value::Null);
    let reported =
        |key: &str| fiscal_number(detail.get(key)).or_else(|| fiscal_number(header?.get(key)));
    if let Some(raw_items) = detail["items"].as_array() {
        for item in items {
            if let Some(raw) = usize::try_from(item.position)
                .ok()
                .and_then(|p| p.checked_sub(1))
                .and_then(|p| raw_items.get(p))
            {
                item.fiscal = ReceiptItemFiscalView {
                    unit: text(&raw["unit"]),
                    quantity_measure_code: code(&raw["itemsQuantityMeasure"]),
                    payment_type_code: code(&raw["paymentType"]),
                    product_type_code: code(&raw["productType"]),
                    supplier_inn: text(&raw["providerInn"]),
                    supplier_name: text(&raw["providerData"]["providerName"]),
                    gtin: text(&raw["productCodeNew"]["code"]["gtin"]),
                    vat_code: code(&raw["nds"]),
                    vat_amount_minor: decimal_rubles(&raw["ndsSum"]).map(super::MoneyCents::get),
                };
            }
        }
    }
    ReceiptFiscalView {
        retail_place: text(&detail["retailPlace"]),
        correction_type: code(&detail["correctionType"]),
        correction_document_date: text(&detail["correctionBase"]["correctionDocumentDate"]),
        reported_drive_number: reported("fiscalDriveNumber"),
        reported_document_number: reported("fiscalDocumentNumber"),
    }
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn code(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
