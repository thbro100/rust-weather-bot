use chrono::{DateTime, Duration, TimeZone, Utc};
use chrono_tz::America::{New_York, Phoenix};
use window_weather_notifications::scheduling::{
    is_quiet_at, next_poll_after, next_quiet_end_after, next_wake_at,
};

fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(year, month, day, hour, minute, 0)
        .unwrap()
}
#[test]
fn quiet_hours_cover_start_but_not_end_and_support_daytime_ranges() {
    assert!(!is_quiet_at(utc(2026, 12, 11, 4, 59), Phoenix, 22, 7));
    assert!(is_quiet_at(utc(2026, 12, 11, 5, 0), Phoenix, 22, 7));
    assert!(is_quiet_at(utc(2026, 12, 11, 13, 59), Phoenix, 22, 7));
    assert!(!is_quiet_at(utc(2026, 12, 11, 14, 0), Phoenix, 22, 7));
    assert!(is_quiet_at(utc(2026, 12, 11, 17, 0), Phoenix, 10, 15));
    assert!(!is_quiet_at(utc(2026, 12, 11, 22, 0), Phoenix, 10, 15));
    assert_eq!(
        next_quiet_end_after(utc(2026, 12, 11, 16, 0), Phoenix, 15).unwrap(),
        utc(2026, 12, 11, 22, 0)
    );
}
#[test]
fn next_morning_end_beats_long_daytime_poll_and_coalesces() {
    let now = utc(2026, 12, 12, 4, 0); // December 11, 21:00 Phoenix
    let morning = utc(2026, 12, 12, 14, 0);
    let poll = utc(2026, 12, 12, 16, 0);
    assert_eq!(next_wake_at(now, poll, Phoenix, 7).unwrap(), morning);
    assert_eq!(next_wake_at(now, morning, Phoenix, 7).unwrap(), morning);
    assert_eq!(
        next_quiet_end_after(morning, Phoenix, 7).unwrap(),
        morning + Duration::days(1)
    );
}
#[test]
fn midnight_end_is_strictly_future() {
    let before = utc(2026, 12, 12, 6, 59);
    let midnight = utc(2026, 12, 12, 7, 0);
    assert_eq!(next_quiet_end_after(before, Phoenix, 0).unwrap(), midnight);
    assert_eq!(
        next_quiet_end_after(midnight, Phoenix, 0).unwrap(),
        midnight + Duration::days(1)
    );
}
#[test]
fn daylight_saving_gap_moves_to_first_valid_local_minute() {
    assert_eq!(
        next_quiet_end_after(utc(2026, 3, 8, 6, 0), New_York, 2).unwrap(),
        utc(2026, 3, 8, 7, 0)
    );
}
#[test]
fn daylight_saving_ambiguity_selects_earliest_still_future_occurrence() {
    let first = utc(2026, 11, 1, 5, 0);
    let second = utc(2026, 11, 1, 6, 0);
    assert_eq!(
        next_quiet_end_after(utc(2026, 11, 1, 4, 0), New_York, 1).unwrap(),
        first
    );
    assert_eq!(
        next_quiet_end_after(utc(2026, 11, 1, 5, 30), New_York, 1).unwrap(),
        second
    );
    assert_eq!(next_quiet_end_after(first, New_York, 1).unwrap(), second);
}
#[test]
fn poll_cadence_stays_anchored_and_skips_elapsed_slots() {
    let started = utc(2026, 12, 11, 0, 0);
    assert_eq!(
        next_poll_after(started, started + Duration::seconds(11), 5),
        started + Duration::seconds(15)
    );
    assert_eq!(
        next_poll_after(started, started, 900),
        started + Duration::minutes(15)
    );
}
#[test]
fn invalid_end_hour_returns_error() {
    assert!(next_quiet_end_after(utc(2026, 12, 11, 0, 0), Phoenix, 24).is_err());
}
