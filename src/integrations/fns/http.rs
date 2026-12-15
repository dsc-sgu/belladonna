use crate::Result;
use crate::application::{FnsAuxiliary, FnsPage, FnsReader, FnsSession};
use chrono::NaiveDate;
use serde_json::value::RawValue;
use tokio_util::sync::CancellationToken;

pub struct FnsHttpReader(fns::Client);

impl FnsHttpReader {
    /// # Errors
    /// Некорректный адрес API или ошибка настройки клиента.
    pub fn new(origin: &str) -> Result<Self> {
        Ok(Self(fns::Client::new(origin)?))
    }
}

#[async_trait::async_trait]
impl FnsReader for FnsHttpReader {
    async fn list_page(
        &self,
        session: &mut FnsSession,
        offset: usize,
        date_from: Option<NaiveDate>,
    ) -> Result<FnsPage> {
        Ok(self.0.list_page(session, offset, date_from).await?)
    }
    async fn get_detail(
        &self,
        session: &mut FnsSession,
        receipt_key: &str,
    ) -> Result<Option<Box<RawValue>>> {
        let result = self.0.get_detail(session, receipt_key).await;
        if let Err(fns::Error::Detail(report)) = &result {
            eprintln!(
                "ФНС: {} {}, ключ чека {:?}, HTTP {}: {}",
                report.method, report.endpoint, receipt_key, report.status, report.reason
            );
        }
        result.map_err(Into::into)
    }
    async fn read_auxiliary(
        &self,
        session: &mut FnsSession,
        cancel: &CancellationToken,
    ) -> FnsAuxiliary {
        let extra = self.0.read_auxiliary(session, cancel).await;
        FnsAuxiliary {
            records: extra.records,
            error: extra.error.map(Into::into),
        }
    }
}
