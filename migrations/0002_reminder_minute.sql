ALTER TABLE reminder_settings ADD COLUMN last_reserved_utc_minute INTEGER;

INSERT INTO reminder_settings(id, cron_expression, enabled)
VALUES (1, '0 18 * * 0', 1)
ON CONFLICT(id) DO NOTHING;
