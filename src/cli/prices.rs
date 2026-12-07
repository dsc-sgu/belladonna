use belladonna::Result;
use belladonna::application::{Application, ReceiptPriceRequest, ReceiptQuantityUnit};
use chrono::NaiveDate;
use clap::Args;
use serde_json::Value;
use std::path::Path;

#[derive(Args)]
pub(super) struct Prices {
    /// Название позиции как в чеке, с учётом регистра.
    #[arg(long)]
    product: String,
    /// Единица сохранённого количества во всех выбранных чеках: piece, g, kg, ml или l.
    #[arg(long)]
    quantity_unit: ReceiptQuantityUnit,
    /// Начало периода в формате ГГГГ-ММ-ДД (включительно).
    #[arg(long)]
    from: NaiveDate,
    /// Конец периода в формате ГГГГ-ММ-ДД (включительно).
    #[arg(long)]
    to: NaiveDate,
    /// Начало базового периода (включительно).
    #[arg(long, requires = "baseline_to")]
    baseline_from: Option<NaiveDate>,
    /// Конец базового периода (включительно, раньше --from).
    #[arg(long, requires = "baseline_from")]
    baseline_to: Option<NaiveDate>,
}

pub(super) async fn execute(directory: &Path, args: Prices) -> Result<Value> {
    let report = Application::receipt_price_history(
        directory,
        ReceiptPriceRequest {
            product: args.product,
            quantity_unit: args.quantity_unit,
            from: args.from,
            to: args.to,
            baseline: args.baseline_from.zip(args.baseline_to),
        },
    )
    .await?;
    Ok(serde_json::to_value(report)?)
}
