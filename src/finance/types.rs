use serde::{Deserialize, Serialize};
use std::fmt;

// На границах (JSON, TOML, Parquet) коды остаются строками, включая ведущие нули.
macro_rules! string_type {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

string_type!(AccountId);
string_type!(AssetId);
string_type!(OperationId);
string_type!(TradeId);
string_type!(ReceiptId);
string_type!(BankId);
string_type!(ExternalId);
string_type!(AccountNumber);
string_type!(Ticker);
string_type!(Mcc);
string_type!(Category);
string_type!(PurchaseClass);

impl Mcc {
    pub(super) fn is_valid(&self) -> bool {
        self.0.len() == 4 && self.0.bytes().all(|b| b.is_ascii_digit())
    }
}
