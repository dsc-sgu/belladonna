use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum AccountType {
    Asset,
    Liability,
    Equity,
    Income,
    Expense,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum PostingSide {
    Debit,
    Credit,
}

impl PostingSide {
    pub(crate) fn opposite(self) -> Self {
        match self {
            Self::Debit => Self::Credit,
            Self::Credit => Self::Debit,
        }
    }
}

impl AccountType {
    pub(crate) fn normal_side(self) -> PostingSide {
        match self {
            Self::Asset | Self::Expense => PostingSide::Debit,
            Self::Liability | Self::Equity | Self::Income => PostingSide::Credit,
        }
    }
}

#[derive(Deserialize, Serialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub struct PostingDraft {
    pub account_id: String,
    pub side: PostingSide,
    pub amount_minor: i64,
}

pub(crate) fn validate_postings(postings: &[PostingDraft]) -> Result<()> {
    let (debit, credit) =
        postings
            .iter()
            .try_fold((0_i64, 0_i64), |(debit, credit), posting| {
                if posting.amount_minor <= 0 {
                    return Err(Error::Invalid("Сумма проводки должна быть положительной"));
                }
                let next = match posting.side {
                    PostingSide::Debit => debit
                        .checked_add(posting.amount_minor)
                        .map(|total| (total, credit)),
                    PostingSide::Credit => credit
                        .checked_add(posting.amount_minor)
                        .map(|total| (debit, total)),
                };
                next.ok_or(Error::Invalid("Переполнение суммы проводок"))
            })?;
    if debit == 0 || debit != credit {
        return Err(Error::Invalid("Дебет и кредит должны быть равны"));
    }
    Ok(())
}
