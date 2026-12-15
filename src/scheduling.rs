use anyhow::{anyhow, Result};
use chrono::{DateTime, Duration, LocalResult, NaiveDate, TimeZone, Timelike, Utc};
use chrono_tz::Tz;

pub fn is_quiet_at(now: DateTime<Utc>, timezone: Tz, start_hour: u8, end_hour: u8) -> bool {
    let hour = now.with_timezone(&timezone).hour() as u8;
    if start_hour < end_hour {
        (start_hour..end_hour).contains(&hour)
    } else {
        hour >= start_hour || hour < end_hour
    }
}

/// Find the earliest occurrence of the next local quiet-end time strictly after now.
pub fn next_quiet_end_after(
    now: DateTime<Utc>,
    timezone: Tz,
    end_hour: u8,
) -> Result<DateTime<Utc>> {
    let today = now.with_timezone(&timezone).date_naive();
    if let Some(candidate) = resolve_end(today, end_hour, timezone, now)? {
        return Ok(candidate);
    }
    let tomorrow = today
        .succ_opt()
        .ok_or_else(|| anyhow!("quiet-end date exceeds supported range"))?;
    resolve_end(tomorrow, end_hour, timezone, now)?
        .ok_or_else(|| anyhow!("could not find a future quiet-end time"))
}

fn resolve_end(
    date: NaiveDate,
    hour: u8,
    timezone: Tz,
    after: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>> {
    let mut local = date
        .and_hms_opt(hour as u32, 0, 0)
        .ok_or_else(|| anyhow!("quiet-end hour is invalid"))?;
    for minute in 0..=180 {
        match timezone.from_local_datetime(&local) {
            LocalResult::Single(value) => {
                return Ok((value.with_timezone(&Utc) > after).then(|| value.with_timezone(&Utc)))
            }
            LocalResult::Ambiguous(a, b) => {
                return Ok([a.with_timezone(&Utc), b.with_timezone(&Utc)]
                    .into_iter()
                    .filter(|value| *value > after)
                    .min())
            }
            LocalResult::None if minute < 180 => {
                local = local
                    .checked_add_signed(Duration::minutes(1))
                    .ok_or_else(|| anyhow!("quiet-end time exceeds supported range"))?
            }
            LocalResult::None => break,
        }
    }
    Err(anyhow!(
        "could not resolve local quiet-end time within 180 minutes"
    ))
}

pub fn next_wake_at(
    now: DateTime<Utc>,
    next_poll: DateTime<Utc>,
    timezone: Tz,
    end_hour: u8,
) -> Result<DateTime<Utc>> {
    Ok(next_poll.min(next_quiet_end_after(now, timezone, end_hour)?))
}

pub fn next_poll_after(
    started_at: DateTime<Utc>,
    now: DateTime<Utc>,
    interval_seconds: u64,
) -> DateTime<Utc> {
    let interval_seconds = i64::try_from(interval_seconds).unwrap_or(i64::MAX);
    if interval_seconds <= 0 {
        return now;
    }
    let elapsed = (now - started_at).num_seconds().max(0);
    let until_next = interval_seconds - elapsed % interval_seconds;
    started_at + Duration::seconds(elapsed.saturating_add(until_next))
}
