use belladonna::Result;
use belladonna::application::{Application, NotificationSink};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use rstest::rstest;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct Notifications(AtomicUsize);

#[async_trait::async_trait]
impl NotificationSink for Notifications {
    async fn notify(&self, _: &Path) -> Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn utc(value: &str) -> DateTime<Utc> {
    value.parse().unwrap()
}

#[tokio::test]
async fn the_same_utc_minute_is_reserved_once_across_clients() {
    let dir = tempfile::tempdir().unwrap();
    let a = Application::open(dir.path(), true).await.unwrap();
    let b = Application::open(dir.path(), false).await.unwrap();
    let sink = Notifications::default();
    let now = utc("2026-12-06T14:00:00Z");
    let zone = chrono_tz::Europe::Saratov;
    assert_eq!(a.get_reminder_schedule().await.unwrap().cron, "0 18 * * 0");
    let (a, b) = tokio::join!(
        a.reminder_tick(now, zone, &sink),
        b.reminder_tick(now, zone, &sink)
    );
    assert_ne!(a.unwrap(), b.unwrap());
    assert_eq!(sink.0.load(Ordering::SeqCst), 1);
}

#[rstest]
#[case::dst_gap("30 2 * * *", "2026-03-29T00:00:00Z", "2026-03-30T02:30:00+02:00")]
#[case::dst_repeat("30 2 * * *", "2026-10-25T00:30:00Z", "2026-10-25T02:30:00+01:00")]
#[case::sunday_alias("0 18 * * 7", "2026-12-06T00:00:00Z", "2026-12-06T18:00:00+01:00")]
#[case::day_or_weekday("0 18 2 * 1", "2026-12-01T00:00:00Z", "2026-12-02T18:00:00+01:00")]
fn preview_handles_cron_day_rules_and_dst(
    #[case] expression: &str,
    #[case] after: &str,
    #[case] first: &str,
) {
    let zone: Tz = chrono_tz::Europe::Berlin;
    let preview = Application::preview_schedule(expression, utc(after), zone, 1).unwrap();
    assert_eq!(preview.next, [first]);
}
