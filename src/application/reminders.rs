use super::Application;
use crate::domain::cron::CronRule;
use crate::{Error, Result};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde::Serialize;
use std::path::Path;

#[derive(Serialize, sqlx::FromRow)]
pub struct ReminderSchedule {
    pub cron: String,
    pub enabled: bool,
}

#[derive(Serialize)]
pub struct SchedulePreview {
    pub description: String,
    pub timezone: String,
    pub next: Vec<String>,
}

#[async_trait::async_trait]
pub trait NotificationSink: Send + Sync {
    async fn notify(&self, data_dir: &Path) -> Result<()>;
}

/// Reads the planning timezone from the operating system.
///
/// # Errors
/// Returns an error if the system timezone does not resolve to an IANA zone.
pub fn system_timezone() -> Result<Tz> {
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|zone| zone.parse().ok())
        .ok_or(Error::Invalid(
            "Не удалось определить системный часовой пояс",
        ))
}

impl Application {
    /// Reads the rule and its switch.
    ///
    /// # Errors
    /// Returns an error if the settings cannot be read.
    pub async fn get_reminder_schedule(&self) -> Result<ReminderSchedule> {
        self.store.reminder_schedule().await
    }

    /// Validates and previews the next occurrences after the given instant.
    ///
    /// # Errors
    /// Returns an error for an invalid expression or count outside 1–100.
    pub fn preview_schedule(
        cron: &str,
        after: DateTime<Utc>,
        zone: Tz,
        count: usize,
    ) -> Result<SchedulePreview> {
        if !(1..=100).contains(&count) {
            return Err(Error::Invalid("Укажите от 1 до 100 ближайших срабатываний"));
        }
        let rule = CronRule::parse(cron)?;
        let next = rule.next(after, zone, count);
        let description = if cron.split_whitespace().eq(["0", "18", "*", "*", "0"]) {
            "По воскресеньям, 18:00".to_owned()
        } else {
            format!(
                "По расписанию {}",
                cron.split_whitespace().collect::<Vec<_>>().join(" ")
            )
        };
        Ok(SchedulePreview {
            description,
            timezone: zone.to_string(),
            next,
        })
    }

    /// Updates the expression while preserving the switch and minute reservation.
    ///
    /// # Errors
    /// Returns an error for invalid cron or storage failure.
    pub async fn save_reminder_schedule(&self, cron: &str) -> Result<ReminderSchedule> {
        CronRule::parse(cron)?;
        self.store
            .set_cron(&cron.split_whitespace().collect::<Vec<_>>().join(" "))
            .await
    }

    /// Turns reminders on or off while preserving the expression.
    ///
    /// # Errors
    /// Returns an error if storage cannot save the setting.
    pub async fn set_reminders_enabled(&self, enabled: bool) -> Result<ReminderSchedule> {
        self.store.set_reminders_enabled(enabled).await
    }

    /// Reserves the matching UTC minute and requests notification delivery once.
    ///
    /// # Errors
    /// Returns an error if reservation or notification delivery fails.
    pub async fn reminder_tick(
        &self,
        now: DateTime<Utc>,
        zone: Tz,
        sink: &dyn NotificationSink,
    ) -> Result<bool> {
        let reserved = self.store.reserve_reminder(now, zone).await?;
        if reserved {
            sink.notify(&self.directory).await?;
        }
        Ok(reserved)
    }
}
