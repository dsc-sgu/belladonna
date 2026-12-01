use qtbridge::{QModelItem, qobject};
use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Deserialize, QModelItem)]
pub struct ConnectionRow {
    connection_id: String,
    name: String,
    provider_key: String,
    selected: bool,
}

#[qobject(Base = QListModel)]
mod connections {
    use super::ConnectionRow;
    use qtbridge::{QListModel, QListModelBase};

    #[derive(Default)]
    pub struct ConnectionsModel {
        rows: Vec<ConnectionRow>,
        next: Vec<ConnectionRow>,
    }

    impl ConnectionsModel {
        pub(crate) fn replace(&mut self, values: Vec<ConnectionRow>) {
            if values != self.rows {
                self.next = values;
                self.reset();
            }
        }
    }

    impl QListModel for ConnectionsModel {
        type Item = ConnectionRow;

        fn len(&self) -> usize {
            self.rows.len()
        }

        fn get(&self, index: usize) -> Option<&Self::Item> {
            self.rows.get(index)
        }

        fn reset_unnotified(&mut self) {
            self.rows = std::mem::take(&mut self.next);
        }
    }
}

#[derive(Clone, Debug, Default, QModelItem)]
pub struct ExpenseCell {
    display: String,
}

#[derive(Deserialize)]
struct ReportRow {
    expense_date: String,
    title: String,
    category: Option<String>,
    amount_cents: i64,
}

impl From<ReportRow> for [ExpenseCell; 4] {
    fn from(row: ReportRow) -> Self {
        let amount = row.amount_cents.unsigned_abs();
        let sign = if row.amount_cents < 0 { "−" } else { "" };
        let formatted = format!("{sign}{},{:02} ₽", amount / 100, amount % 100);
        [
            row.expense_date,
            row.title,
            row.category.unwrap_or_default(),
            formatted,
        ]
        .map(|display| ExpenseCell { display })
    }
}

#[qobject(Base = QTableModel)]
mod expenses {
    use super::ExpenseCell;
    use qtbridge::{QTableModel, QTableModelBase};
    use serde_json::Value;

    #[derive(Default)]
    pub struct ExpensesModel {
        rows: Vec<[ExpenseCell; 4]>,
        next: Vec<[ExpenseCell; 4]>,
    }

    impl ExpensesModel {
        pub(crate) fn replace(&mut self, value: &Value) {
            let Ok(entries) = serde_json::from_value::<Vec<super::ReportRow>>(value.clone()) else {
                return;
            };
            self.next = entries.into_iter().map(Into::into).collect();
            self.reset();
        }
    }

    impl QTableModel for ExpensesModel {
        type Item = ExpenseCell;

        fn row_count(&self) -> usize {
            self.rows.len()
        }

        fn column_count(&self) -> usize {
            4
        }

        fn get(&self, (row, column): (usize, usize)) -> Option<&Self::Item> {
            self.rows.get(row)?.get(column)
        }

        fn reset_unnotified(&mut self) {
            self.rows = std::mem::take(&mut self.next);
        }
    }
}

pub use connections::ConnectionsModel;
pub use expenses::ExpensesModel;
