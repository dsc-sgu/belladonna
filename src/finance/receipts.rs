use super::{Decimal, Error, Operation, PurchaseClass, ReceiptId, Result, model::Rules};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime};
use chrono_tz::{
    Europe::{Moscow, Samara, Saratov},
    Tz,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Receipt {
    pub id: ReceiptId,
    pub local_date: NaiveDate,
    pub local_time: NaiveTime,
    pub time_zone: Option<Tz>,
    /// Момент расчёта известен только для однозначного местного времени кассы.
    pub occurred_at: Option<DateTime<FixedOffset>>,
    pub operation_type: u8,
    pub fiscal_drive_number: String,
    pub fiscal_document_number: u64,
    pub correction_type: Option<u8>,
    pub correction_document_date: Option<String>,
    pub total: Decimal,
    pub electronic_amount: Option<Decimal>,
    pub cash_amount: Option<Decimal>,
    pub advance_amount: Option<Decimal>,
    pub credit_amount: Option<Decimal>,
    pub other_amount: Option<Decimal>,
    pub seller_name: Option<String>,
    pub seller_inn: Option<String>,
    pub retail_place: Option<String>,
    pub retail_place_address: Option<String>,
    pub items: Vec<Item>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    pub title: Option<String>,
    pub amount: Decimal,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub unit: Option<String>,
    pub quantity_measure_code: Option<u16>,
    pub payment_type_code: Option<u8>,
    pub product_type_code: Option<u8>,
    pub supplier_inn: Option<String>,
    pub supplier_name: Option<String>,
    pub gtin: Option<String>,
    pub vat_code: Option<u8>,
    pub vat_amount: Option<Decimal>,
    pub purchase_class: Option<PurchaseClass>,
}

// Сопоставляем только целые компоненты адреса: «ул. Московская» не означает Москву.
fn register_zone(address: &str) -> Option<Tz> {
    let mut zone = None;
    for part in address.to_lowercase().split([',', ';']) {
        let place = part
            .split(|c: char| !c.is_alphabetic())
            .filter(|word| {
                !matches!(
                    *word,
                    "" | "г" | "город" | "обл" | "область" | "респ" | "республика"
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        let candidate = match place.as_str() {
            "саратов" | "саратовская" | "энгельс" => Saratov,
            "самара" | "самарская" | "тольятти" => Samara,
            "москва"
            | "московская"
            | "казань"
            | "татарстан"
            | "нижний новгород"
            | "нижегородская"
            | "санкт петербург"
            | "ленинградская" => Moscow,
            _ => continue,
        };
        if zone
            .replace(candidate)
            .is_some_and(|previous| previous != candidate)
        {
            return None;
        }
    }
    zone
}

impl Receipt {
    fn from_fns(source: fns::Receipt, rules: &Rules) -> Result<Self> {
        let local_date = source.date_time.date();
        let local_time = source.date_time.time();
        let time_zone = source
            .retail_place_address
            .as_deref()
            .and_then(register_zone);
        let occurred_at = time_zone
            .and_then(|zone| {
                local_date
                    .and_time(local_time)
                    .and_local_timezone(zone)
                    .single()
            })
            .map(|t| t.fixed_offset());
        let id = source.id().into();
        let items = source
            .items
            .into_iter()
            .map(|item| {
                if !super::decimal::fits(item.quantity) {
                    return Err(super::decimal::PRECISION);
                }
                Ok(Item {
                    purchase_class: item
                        .name
                        .as_ref()
                        .and_then(|title| rules.purchases.get(title.trim()))
                        .cloned(),
                    title: item.name,
                    amount: item.sum,
                    quantity: item.quantity,
                    unit_price: item.price,
                    unit: item.unit,
                    quantity_measure_code: item.items_quantity_measure,
                    payment_type_code: item.payment_type,
                    product_type_code: item.product_type,
                    supplier_inn: item.provider_inn,
                    supplier_name: item.provider_data.and_then(|p| p.provider_name),
                    gtin: item
                        .product_code_new
                        .and_then(|p| p.code)
                        .and_then(|c| c.gtin),
                    vat_code: item.nds,
                    vat_amount: item.nds_sum,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            id,
            local_date,
            local_time,
            time_zone,
            occurred_at,
            operation_type: source.operation_type,
            fiscal_drive_number: source.fiscal_drive_number,
            fiscal_document_number: source.fiscal_document_number,
            correction_type: source.correction_type,
            correction_document_date: source
                .correction_base
                .and_then(|c| c.correction_document_date),
            total: source.total_sum,
            electronic_amount: source.ecash_total_sum,
            cash_amount: source.cash_total_sum,
            advance_amount: source.prepaid_sum,
            credit_amount: source.credit_sum,
            other_amount: source.provision_sum,
            seller_name: source.user,
            seller_inn: source.user_inn,
            retail_place: source.retail_place,
            retail_place_address: source.retail_place_address,
            items,
        })
    }

    fn payment_minute(&self) -> Option<i64> {
        if self.operation_type != 1
            || self.total <= Decimal::ZERO
            || self
                .electronic_amount
                .is_some_and(|value| value != self.total)
            || [
                self.cash_amount,
                self.advance_amount,
                self.credit_amount,
                self.other_amount,
            ]
            .into_iter()
            .flatten()
            .any(|value| !value.is_zero())
            || self.items.is_empty()
        {
            return None;
        }
        Some(self.occurred_at?.timestamp().div_euclid(60))
    }
}

#[derive(Default)]
pub(super) struct Receipts(BTreeMap<ReceiptId, Receipt>);

impl Receipts {
    pub(super) fn add(&mut self, source: fns::Receipt, rules: &Rules) -> Result<()> {
        let receipt = Receipt::from_fns(source, rules)?;
        if let Some(old) = self.0.get(&receipt.id) {
            if *old != receipt {
                return Err(Error::Invalid("Противоречивые данные одного чека ФНС"));
            }
        } else {
            self.0.insert(receipt.id.clone(), receipt);
        }
        Ok(())
    }

    pub(super) fn attach(self, operations: &mut [Operation]) -> Vec<Receipt> {
        // ФНС часто передаёт только минуту. Сравниваем минуты UTC, в том числе через полночь.
        const WINDOW: i64 = 2;
        let receipts: Vec<_> = self.0.into_values().collect();
        let mut index = BTreeSet::new();
        for (i, receipt) in receipts.iter().enumerate() {
            if let Some(minute) = receipt.payment_minute() {
                index.insert((receipt.total, minute, i));
            }
        }
        // Сначала считаем все связи в обе стороны: чек с двумя кандидатами не
        // становится однозначным из-за того, что один из них уже занят.
        let mut counts = vec![0_usize; receipts.len()];
        let mut pairs = Vec::new();
        for op in operations {
            op.receipt_id = None;
            let Some((_, amount)) = op.purchase().filter(|(id, _)| id.as_str() == "RUB") else {
                continue;
            };
            let minute = op.occurred_at.timestamp().div_euclid(60);
            let range = (amount, minute - WINDOW, 0)..=(amount, minute + WINDOW, usize::MAX);
            let mut matches = 0_usize;
            let mut candidate = None;
            for &(_, _, i) in index.range(range) {
                counts[i] += 1;
                matches += 1;
                candidate = Some(i);
            }
            if let (1, Some(i)) = (matches, candidate) {
                pairs.push((op, i));
            }
        }
        for (op, i) in pairs {
            if counts[i] == 1 {
                op.receipt_id = Some(receipts[i].id.clone());
            }
        }
        receipts
    }
}
