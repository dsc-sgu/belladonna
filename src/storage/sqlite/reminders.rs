use super::SqliteStore;
use crate::Result;
use crate::application::ReminderSchedule;
use crate::domain::cron::CronRule;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;

impl SqliteStore {
    pub(crate) async fn reminder_schedule(&self) -> Result<ReminderSchedule> {
        Ok(sqlx::query_as(
            "SELECT cron_expression AS cron, enabled FROM reminder_settings WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await?)
    }

    pub(crate) async fn set_cron(&self, cron: &str) -> Result<ReminderSchedule> {
        Ok(sqlx::query_as(
            "UPDATE reminder_settings SET cron_expression = ? WHERE id = 1
             RETURNING cron_expression AS cron, enabled",
        )
        .bind(cron)
        .fetch_one(&self.pool)
        .await?)
    }

    pub(crate) async fn set_reminders_enabled(&self, enabled: bool) -> Result<ReminderSchedule> {
        Ok(sqlx::query_as(
            "UPDATE reminder_settings SET enabled = ? WHERE id = 1 RETURNING cron_expression AS cron, enabled"
        ).bind(enabled).fetch_one(&self.pool).await?)
    }

    pub(crate) async fn reserve_reminder(&self, now: DateTime<Utc>, zone: Tz) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let schedule: ReminderSchedule = sqlx::query_as(
            "SELECT cron_expression AS cron, enabled FROM reminder_settings WHERE id = 1",
        )
        .fetch_one(&mut *tx)
        .await?;
        let reserved = if schedule.enabled
            && CronRule::parse(&schedule.cron)?.matches(now.with_timezone(&zone))
        {
            let minute = now.timestamp().div_euclid(60);
            sqlx::query(
                "UPDATE reminder_settings SET last_reserved_utc_minute = ?1
                 WHERE id = 1 AND (last_reserved_utc_minute IS NULL OR last_reserved_utc_minute < ?1)"
            ).bind(minute).execute(&mut *tx).await?.rows_affected() == 1
        } else {
            false
        };
        tx.commit().await?;
        Ok(reserved)
    }
}
