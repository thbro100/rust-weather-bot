use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};

use crate::{
    decision,
    notify::NtfyClient,
    scheduling::{is_quiet_at, next_poll_after, next_wake_at},
    state::{FileStateStore, StateStore},
    tick::plan_tick,
    weather::WeatherClient,
    Config, DecisionState, Field, Notification, Observation,
};

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

#[async_trait]
pub trait RuntimeServices: Send + Sync {
    async fn fetch(&self, evaluated_at: DateTime<Utc>) -> anyhow::Result<Observation>;
    async fn publish(&self, notification: &Notification) -> anyhow::Result<()>;
}

pub struct HttpServices {
    weather: WeatherClient,
    ntfy: NtfyClient,
}
impl HttpServices {
    pub fn new(config: &Config) -> anyhow::Result<Self> {
        Ok(Self {
            weather: WeatherClient::new(config)?,
            ntfy: NtfyClient::new(config)?,
        })
    }
}
#[async_trait]
impl RuntimeServices for HttpServices {
    async fn fetch(&self, evaluated_at: DateTime<Utc>) -> anyhow::Result<Observation> {
        self.weather.fetch(evaluated_at).await
    }
    async fn publish(&self, notification: &Notification) -> anyhow::Result<()> {
        self.ntfy.publish(notification).await
    }
}

/// Evaluate fresh provider data, advance durable state, and publish messages
/// that are eligible at this instant. The clock and I/O are injectable for
/// deterministic runtime tests.
pub async fn evaluate_tick<C, S, T>(
    config: &Config,
    previous: &DecisionState,
    clock: &C,
    services: &S,
    store: &T,
) -> anyhow::Result<DecisionState>
where
    C: Clock,
    S: RuntimeServices,
    T: StateStore,
{
    let now = clock.now();
    let observation = match services.fetch(now).await {
        Ok(observation) => observation,
        Err(_) => {
            tracing::warn!("weather evaluation failed before fields could be normalized");
            unavailable_observation(now, "weather request unavailable")
        }
    };

    let max_age =
        Duration::seconds(i64::try_from(config.max_observation_age_seconds).unwrap_or(i64::MAX));
    let evaluation = decision::evaluate(&observation, &config.thresholds, max_age, previous);
    let plan = plan_tick(config, previous, evaluation, now);
    let mut next = plan.state;
    store.save(&next).await?;
    for pending in plan.notifications {
        if is_quiet_at(
            clock.now(),
            config.timezone,
            config.quiet_start_hour,
            config.quiet_end_hour,
        ) {
            break;
        }
        if services.publish(pending.notification()).await.is_ok() {
            pending.acknowledge(&mut next);
            store.save(&next).await?;
        } else {
            tracing::warn!("notification publish failed; will retry if still eligible");
        }
    }
    Ok(next)
}

#[async_trait]
pub trait Sleeper: Send + Sync {
    async fn sleep_until(&self, deadline: DateTime<Utc>) -> anyhow::Result<()>;
}

pub struct TokioSleeper;
#[async_trait]
impl Sleeper for TokioSleeper {
    async fn sleep_until(&self, deadline: DateTime<Utc>) -> anyhow::Result<()> {
        let duration = (deadline - Utc::now()).to_std().unwrap_or_default();
        tokio::time::sleep(duration).await;
        Ok(())
    }
}

/// Construct adapters once, load state, and start the polling loop.
pub async fn run(config: &Config) -> anyhow::Result<()> {
    let store = FileStateStore::new(&config.state_path);
    let current_state = store.load().await?;
    let services = HttpServices::new(config)?;
    run_loop(
        config,
        current_state,
        &SystemClock,
        &services,
        &store,
        &TokioSleeper,
    )
    .await
}

/// Evaluate immediately, then schedule future anchored polls and quiet-hour ends.
pub async fn run_loop<C: Clock, S: RuntimeServices, T: StateStore, L: Sleeper>(
    config: &Config,
    mut current_state: DecisionState,
    clock: &C,
    services: &S,
    store: &T,
    sleeper: &L,
) -> anyhow::Result<()> {
    let started_at = clock.now();
    loop {
        current_state = evaluate_tick(config, &current_state, clock, services, store).await?;
        let now = clock.now();
        let next_poll = next_poll_after(started_at, now, config.poll_interval_seconds);
        let wake_at = next_wake_at(now, next_poll, config.timezone, config.quiet_end_hour)?;
        sleeper.sleep_until(wake_at).await?;
    }
}

fn unavailable_observation(evaluated_at: DateTime<Utc>, reason: &str) -> Observation {
    let unavailable_number = || Field::<f64>::unavailable(reason);
    Observation {
        evaluated_at,
        temperature_f: unavailable_number(),
        precipitation_mm: unavailable_number(),
        wind_mph: unavailable_number(),
        wind_gust_mph: unavailable_number(),
        precipitation_probability_pct: unavailable_number(),
        us_aqi: Field::<u16>::unavailable(reason),
    }
}
