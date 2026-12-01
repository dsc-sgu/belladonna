use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum PaymentDirection {
    Incoming,
    Outgoing,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum ObligationDirection {
    Payable,
    Receivable,
}

impl ObligationDirection {
    pub(crate) fn settlement_direction(self) -> PaymentDirection {
        match self {
            Self::Payable => PaymentDirection::Outgoing,
            Self::Receivable => PaymentDirection::Incoming,
        }
    }
}

pub(crate) fn available_after(available: i64, requested: i64) -> Option<i64> {
    (requested > 0 && requested <= available).then(|| available - requested)
}
