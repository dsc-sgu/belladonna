pub(crate) mod cron;
pub(crate) mod economy;
pub(crate) mod ledger;
use crate::{Error, Result};
use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct MoneyCents(i64);

impl MoneyCents {
    pub(crate) fn nonnegative(value: i64) -> Result<Self> {
        if value < 0 {
            return Err(Error::Invalid(
                "Фискальная сумма должна быть неотрицательной",
            ));
        }
        Ok(Self(value))
    }

    pub(crate) fn rubles(value: &str) -> Result<Self> {
        let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
        if whole.is_empty()
            || !whole.bytes().all(|byte| byte.is_ascii_digit())
            || fraction.len() > 2
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(Error::Invalid(
                "Сумма списка ФНС должна быть указана с точностью до копейки",
            ));
        }
        let fraction_cents = match fraction.len() {
            0 => 0,
            1 => fraction.parse::<i64>().unwrap_or_default() * 10,
            _ => fraction.parse::<i64>().unwrap_or_default(),
        };
        whole
            .parse::<i64>()
            .ok()
            .and_then(|rubles| rubles.checked_mul(100))
            .and_then(|cents| cents.checked_add(fraction_cents))
            .map(Self)
            .ok_or(Error::Invalid("Переполнение суммы в копейках"))
    }

    pub(crate) fn checked_add(self, other: Self) -> Result<Self> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(Error::Invalid("Переполнение суммы в копейках"))
    }

    pub(crate) fn get(self) -> i64 {
        self.0
    }

    pub(crate) fn for_return(self) -> Self {
        Self(-self.0)
    }
}

pub(crate) struct FiscalIdentity {
    pub(crate) drive: String,
    pub(crate) document: String,
    pub(crate) sign: String,
}

#[derive(Serialize)]
pub(crate) struct Seller {
    pub(crate) name: Option<String>,
    pub(crate) inn: Option<String>,
}

pub(crate) struct StoreLocation {
    pub(crate) name: String,
    pub(crate) address: String,
}

pub(crate) struct Receipt {
    pub(crate) key: String,
    pub(crate) identity: Option<FiscalIdentity>,
    pub(crate) occurred_at: time::PrimitiveDateTime,
    pub(crate) seller: Seller,
    pub(crate) store: Option<StoreLocation>,
    pub(crate) reported_total: MoneyCents,
    pub(crate) detail: Option<Vec<ReceiptItem>>,
    pub(crate) operation: Option<FiscalOperation>,
}

impl Receipt {
    pub(crate) fn item_total(&self) -> Result<Option<MoneyCents>> {
        self.detail
            .as_ref()
            .map(|items| {
                items
                    .iter()
                    .try_fold(MoneyCents(0), |sum, item| sum.checked_add(item.amount))
            })
            .transpose()
    }
}

pub(crate) struct ReceiptItem {
    pub(crate) title: String,
    pub(crate) amount: MoneyCents,
    pub(crate) quantity: Option<String>,
    pub(crate) price: Option<MoneyCents>,
}

#[derive(Clone, Copy)]
pub(crate) enum FiscalOperation {
    Sale,
    SaleReturn,
    Expense,
    ExpenseReturn,
}

impl FiscalOperation {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Sale => "sale",
            Self::SaleReturn => "sale_return",
            Self::Expense => "expense",
            Self::ExpenseReturn => "expense_return",
        }
    }

    pub(crate) fn expense_amount(self, amount: MoneyCents) -> MoneyCents {
        match self {
            Self::SaleReturn => amount.for_return(),
            _ => amount,
        }
    }
}
