use crate::{Error, Result};
use chrono::{DateTime, Datelike, NaiveDate, Offset, TimeZone, Timelike, Utc};
use chrono_tz::Tz;

const INVALID: Error = Error::Invalid("Некорректное пятичастное выражение cron");

pub(crate) struct CronRule {
    minute: Field,
    hour: Field,
    month_day: Field,
    month: Field,
    weekday: Field,
}

struct Field {
    bits: u64,
    wildcard: bool,
}

impl Field {
    fn parse(text: &str, min: u32, max: u32) -> Result<Self> {
        let mut bits = 0;
        for part in text.split(',') {
            let (range, step) = if let Some((range, step)) = part.split_once('/') {
                let step = step
                    .parse::<usize>()
                    .ok()
                    .filter(|step| *step > 0)
                    .ok_or(INVALID)?;
                (range, step)
            } else {
                (part, 1)
            };
            let (start, end) = if range == "*" {
                (min, max)
            } else if let Some((start, end)) = range.split_once('-') {
                (number(start, min, max)?, number(end, min, max)?)
            } else {
                let value = number(range, min, max)?;
                (value, if part.contains('/') { max } else { value })
            };
            if start > end {
                return Err(INVALID);
            }
            for value in (start..=end).step_by(step) {
                bits |= 1u64 << value;
            }
        }
        Ok(Self {
            bits,
            wildcard: text == "*",
        })
    }

    fn contains(&self, value: u32) -> bool {
        self.bits & (1u64 << value) != 0
    }

    fn values(&self, max: u32) -> impl Iterator<Item = u32> + '_ {
        (0..=max).filter(|value| self.contains(*value))
    }
}

fn number(text: &str, min: u32, max: u32) -> Result<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(INVALID);
    }
    text.parse()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or(INVALID)
}

impl CronRule {
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let parts: Vec<_> = text.split_whitespace().collect();
        let [minute, hour, month_day, month, weekday] = parts.as_slice() else {
            return Err(INVALID);
        };
        let mut weekday = Field::parse(weekday, 0, 7)?;
        if weekday.contains(7) {
            weekday.bits = (weekday.bits & !(1 << 7)) | 1;
        }
        Ok(Self {
            minute: Field::parse(minute, 0, 59)?,
            hour: Field::parse(hour, 0, 23)?,
            month_day: Field::parse(month_day, 1, 31)?,
            month: Field::parse(month, 1, 12)?,
            weekday,
        })
    }

    fn matches_date(&self, date: NaiveDate) -> bool {
        let day = self.month_day.contains(date.day());
        let weekday = self.weekday.contains(date.weekday().num_days_from_sunday());
        let selected_day = if self.month_day.wildcard || self.weekday.wildcard {
            day && weekday
        } else {
            day || weekday
        };
        self.month.contains(date.month()) && selected_day
    }

    pub(crate) fn matches(&self, time: DateTime<Tz>) -> bool {
        self.matches_date(time.date_naive())
            && self.hour.contains(time.hour())
            && self.minute.contains(time.minute())
    }

    pub(crate) fn next(&self, after: DateTime<Utc>, zone: Tz, count: usize) -> Vec<String> {
        let mut day = after.with_timezone(&zone).date_naive();
        let mut result = Vec::new();
        // One Gregorian cycle contains every possible combination of calendar fields.
        for _ in 0..146_098 {
            if self.matches_date(day) {
                for hour in self.hour.values(23) {
                    for minute in self.minute.values(59) {
                        if let Some(local) = day.and_hms_opt(hour, minute, 0) {
                            let options = zone.from_local_datetime(&local);
                            for date in [options.earliest(), options.latest()].into_iter().flatten()
                            {
                                if date > after {
                                    result.push(date);
                                }
                            }
                        }
                    }
                }
                result.sort_unstable();
                result.dedup();
                if result.len() >= count {
                    break;
                }
            }
            let Some(next) = day.succ_opt() else { break };
            day = next;
        }
        result
            .into_iter()
            .take(count)
            .map(|date| date.with_timezone(&date.offset().fix()).to_rfc3339())
            .collect()
    }
}
