use crate::domain::{FiscalOperation, MoneyCents, Receipt, ReceiptItem};
use crate::{Error, Result};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Archive {
    version: u32,
    pub(crate) account_id: Option<String>,
    receipts: BTreeMap<String, Box<RawValue>>,
    #[serde(default)]
    fiscal_data: BTreeMap<String, Box<RawValue>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    #[serde(default)]
    key: Option<String>,
    created_date: String,
    total_sum: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    total_sum: Option<i64>,
    operation_type: Option<u8>,
    date_time: Option<String>,
    items: Option<Vec<Item>>,
}

#[derive(Deserialize)]
struct Item {
    name: String,
    sum: i64,
}

pub(crate) struct IncomingReceipt<'a> {
    pub(crate) receipt: Receipt,
    pub(crate) header: &'a RawValue,
    pub(crate) detail: Option<&'a RawValue>,
}

impl Archive {
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let archive: Self = serde_json::from_str(text)?;
        if archive.version != 1 {
            return Err(Error::Invalid("Поддерживается версия архива ФНС 1"));
        }
        Ok(archive)
    }

    pub(crate) fn receipts(&self) -> impl Iterator<Item = Result<IncomingReceipt<'_>>> {
        self.receipts.iter().map(|(key, raw)| {
            let header: Header = serde_json::from_str(raw.get())?;
            if key.is_empty() || header.key.as_ref().is_some_and(|value| value != key) {
                return Err(Error::Invalid("Ключ записи не совпадает с ключом чека ФНС"));
            }
            let raw_detail = self.fiscal_data.get(key).map(Box::as_ref);
            let detail: Option<Detail> = raw_detail
                .map(|value| serde_json::from_str(value.get()))
                .transpose()?;
            let operation = match detail.as_ref().and_then(|value| value.operation_type) {
                Some(1) => Some(FiscalOperation::Sale),
                Some(2) => Some(FiscalOperation::SaleReturn),
                Some(3) => Some(FiscalOperation::Expense),
                Some(4) => Some(FiscalOperation::ExpenseReturn),
                _ => None,
            };
            let reported_total = detail
                .as_ref()
                .and_then(|value| value.total_sum)
                .map_or_else(
                    || MoneyCents::rubles(&header.total_sum),
                    MoneyCents::nonnegative,
                )?;
            let occurred_at = detail
                .as_ref()
                .and_then(|value| value.date_time.clone())
                .unwrap_or(header.created_date);
            let items = detail
                .and_then(|value| value.items)
                .map(|items| {
                    items
                        .into_iter()
                        .map(|item| {
                            Ok(ReceiptItem {
                                title: item.name,
                                amount: MoneyCents::nonnegative(item.sum)?,
                            })
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?;
            Ok(IncomingReceipt {
                receipt: Receipt {
                    key: key.clone(),
                    occurred_at,
                    reported_total,
                    detail: items,
                    operation,
                },
                header: raw,
                detail: raw_detail,
            })
        })
    }
}
