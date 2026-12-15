pub(crate) mod http;

use crate::domain::{
    FiscalIdentity, FiscalOperation, MoneyCents, Receipt, ReceiptItem, Seller, StoreLocation,
};
use crate::{Error, Result};
pub(crate) use ::fns::{Archive, account_id};
use serde_json::{Value, value::RawValue};

impl From<::fns::Error> for Error {
    fn from(err: ::fns::Error) -> Self {
        use ::fns::Error as Source;
        match err {
            Source::Invalid(reason) => Self::Invalid(reason),
            Source::Http(source) => Self::Http {
                provider: "ФНС",
                source,
            },
            Source::AccountMismatch => Self::AccountMismatch,
            Source::SessionExpired => Self::FnsSessionExpired,
            Source::Json(source) => Self::Json(source),
            Source::Payload { record, source } => Self::FnsPayload {
                record,
                source: Some(source),
            },
            Source::HttpStatus(report) => Self::FnsHttpStatus(report),
            Source::Detail(report) => Self::FnsDetailDiagnostics(vec![*report]),
            Source::Cancelled => Self::Cancelled,
        }
    }
}

pub(crate) struct IncomingReceipt<'a> {
    pub(crate) electronic_amount: Option<MoneyCents>,
    pub(crate) receipt: Receipt,
    pub(crate) header: &'a RawValue,
    pub(crate) detail: Option<&'a RawValue>,
}

pub(crate) fn receipts(archive: &Archive) -> Result<Vec<IncomingReceipt<'_>>> {
    archive.receipts().map(|record| incoming(record?)).collect()
}

fn incoming(source: ::fns::Receipt<'_>) -> Result<IncomingReceipt<'_>> {
    let operation = match source.operation_type {
        Some(1) => Some(FiscalOperation::Sale),
        Some(2) => Some(FiscalOperation::SaleReturn),
        Some(3) => Some(FiscalOperation::Expense),
        Some(4) => Some(FiscalOperation::ExpenseReturn),
        _ => None,
    };
    let reported_total = MoneyCents::nonnegative(source.reported_total)?;
    let seller = Seller {
        name: source.seller_name,
        inn: source.seller_inn,
    };
    let store = source
        .retail_place_address
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(|address| {
            let name = source
                .retail_place
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .or(seller.name.as_deref())
                .unwrap_or(address);
            StoreLocation {
                name: name.into(),
                address: address.into(),
            }
        });
    let identity = source.identity.map(|id| FiscalIdentity {
        drive: id.drive,
        document: id.document,
        sign: id.sign,
    });
    let detail = source
        .items
        .map(|items| {
            items
                .into_iter()
                .map(receipt_item)
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    Ok(IncomingReceipt {
        electronic_amount: source
            .electronic_amount
            .map(MoneyCents::nonnegative)
            .transpose()?,
        receipt: Receipt {
            key: source.key.to_owned(),
            identity,
            occurred_at: source.occurred_at,
            seller,
            store,
            reported_total,
            detail,
            operation,
        },
        header: source.header,
        detail: source.detail,
    })
}

fn receipt_item(item: ::fns::Item) -> Result<ReceiptItem> {
    Ok(ReceiptItem {
        title: item
            .name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Позиция без названия".into()),
        amount: MoneyCents::nonnegative(item.sum)?,
        quantity: item.quantity.map(quantity_decimal).transpose()?,
        price: item.price.map(MoneyCents::nonnegative).transpose()?,
    })
}

fn quantity_decimal(value: Value) -> Result<String> {
    let invalid = Error::Invalid("Некорректное количество в позиции чека");
    let text = match value {
        Value::String(value) => value,
        Value::Number(value) => value.to_string(),
        _ => return Err(invalid),
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(invalid);
    }
    Ok(text)
}
