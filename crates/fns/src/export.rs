use crate::{Client, Error, Result, Session, receipt_key};
use chrono::NaiveDate;
use serde_json::value::RawValue;
use std::collections::HashSet;

/// Только фискальные документы, без профиля, данных сессии и служебных заголовков.
pub struct Download {
    pub documents: Vec<Box<RawValue>>,
    pub unavailable: usize,
}

impl Client {
    /// Читает список чеков и запрашивает детализацию каждого уникального ключа.
    ///
    /// # Errors
    /// Сбой запроса, некорректный документ или страница без продвижения.
    pub async fn download(
        &self,
        session: &mut Session,
        from: Option<NaiveDate>,
    ) -> Result<Download> {
        let mut seen = HashSet::new();
        let mut documents = Vec::new();
        let mut unavailable = 0;
        let mut offset = 0;
        loop {
            let page = self.list_page(session, offset, from).await?;
            offset += page.receipts.len();
            let previous = seen.len();
            for header in page.receipts {
                let key = receipt_key(&header)?;
                if !seen.insert(key.clone()) {
                    continue;
                }
                match self.get_detail(session, &key).await? {
                    Some(doc) => documents.push(doc),
                    None => unavailable += 1,
                }
            }
            if !page.has_more {
                return Ok(Download {
                    documents,
                    unavailable,
                });
            }
            if previous == seen.len() {
                return Err(Error::Invalid("ФНС не вернула следующую страницу чеков"));
            }
        }
    }
}
