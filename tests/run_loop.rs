mod support;
use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use std::sync::Mutex;
use window_weather_notifications::{
    runtime::{self, Clock, RuntimeServices, Sleeper},
    state::StateStore,
    DecisionState, Notification, Observation,
};

struct FakeClock(Mutex<DateTime<Utc>>);
impl Clock for FakeClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }
}
struct FakeServices<'a> {
    clock: &'a FakeClock,
    starts: Mutex<Vec<DateTime<Utc>>>,
    first_duration: Duration,
}
#[async_trait]
impl RuntimeServices for FakeServices<'_> {
    async fn fetch(&self, evaluated_at: DateTime<Utc>) -> anyhow::Result<Observation> {
        let mut starts = self.starts.lock().unwrap();
        starts.push(evaluated_at);
        if starts.len() == 1 {
            *self.clock.0.lock().unwrap() += self.first_duration;
        }
        Ok(support::clear_observation(evaluated_at))
    }
    async fn publish(&self, _: &Notification) -> anyhow::Result<()> {
        Ok(())
    }
}
#[derive(Default)]
struct Store(Mutex<DecisionState>);
#[async_trait]
impl StateStore for Store {
    async fn load(&self) -> anyhow::Result<DecisionState> {
        Ok(self.0.lock().unwrap().clone())
    }
    async fn save(&self, state: &DecisionState) -> anyhow::Result<()> {
        *self.0.lock().unwrap() = state.clone();
        Ok(())
    }
}
struct FakeSleeper<'a> {
    clock: &'a FakeClock,
    deadlines: Mutex<Vec<DateTime<Utc>>>,
    wakes: usize,
}
#[async_trait]
impl Sleeper for FakeSleeper<'_> {
    async fn sleep_until(&self, deadline: DateTime<Utc>) -> anyhow::Result<()> {
        let mut deadlines = self.deadlines.lock().unwrap();
        deadlines.push(deadline);
        if deadlines.len() > self.wakes {
            anyhow::bail!("test stop");
        }
        *self.clock.0.lock().unwrap() = deadline;
        Ok(())
    }
}
fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, h, min, 0).unwrap()
}
async fn exercise(
    start: DateTime<Utc>,
    interval: u64,
    duration: Duration,
    wakes: usize,
) -> (Vec<DateTime<Utc>>, Vec<DateTime<Utc>>) {
    let mut config = support::test_config();
    config.poll_interval_seconds = interval;
    let clock = FakeClock(Mutex::new(start));
    let services = FakeServices {
        clock: &clock,
        starts: Mutex::new(Vec::new()),
        first_duration: duration,
    };
    let sleeper = FakeSleeper {
        clock: &clock,
        deadlines: Mutex::new(Vec::new()),
        wakes,
    };
    let error = runtime::run_loop(
        &config,
        DecisionState::default(),
        &clock,
        &services,
        &Store::default(),
        &sleeper,
    )
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), "test stop");
    let deadlines = sleeper.deadlines.into_inner().unwrap();
    let starts = services.starts.into_inner().unwrap();
    (starts, deadlines)
}
#[tokio::test]
async fn slow_tick_skips_elapsed_poll_slots() {
    let start = utc(2026, 12, 11, 15, 0);
    let (starts, deadlines) = exercise(start, 5, Duration::seconds(11), 0).await;
    assert_eq!(starts, vec![start]);
    assert_eq!(deadlines, vec![start + Duration::seconds(15)]);
}
#[tokio::test]
async fn coincident_poll_and_morning_wake_evaluate_once() {
    let start = utc(2026, 12, 11, 13, 55);
    let morning = utc(2026, 12, 11, 14, 0);
    let (starts, deadlines) = exercise(start, 300, Duration::zero(), 1).await;
    assert_eq!(starts, vec![start, morning]);
    assert_eq!(deadlines, vec![morning, morning + Duration::minutes(5)]);
}
#[tokio::test]
async fn long_daytime_interval_wakes_at_morning_boundary() {
    let start = utc(2026, 12, 12, 4, 0);
    let morning = utc(2026, 12, 12, 14, 0);
    let (starts, deadlines) = exercise(start, 12 * 3600, Duration::zero(), 1).await;
    assert_eq!(starts, vec![start, morning]);
    assert_eq!(deadlines, vec![morning, utc(2026, 12, 12, 16, 0)]);
}
