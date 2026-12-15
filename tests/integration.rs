mod support;
use std::collections::VecDeque;
use std::sync::Mutex;
use support::{clear_observation as observation, TestDirectory};

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use window_weather_notifications::{
    runtime::{self, Clock, RuntimeServices},
    state, Config, DataEpisode, DecisionState, Field, Notification, Observation, Recommendation,
};

struct FixedClock(DateTime<Utc>);

impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        self.0
    }
}

#[derive(Default)]
struct FakeServices {
    observations: Mutex<VecDeque<Observation>>,
    publish_results: Mutex<VecDeque<bool>>,
    attempts: Mutex<Vec<Notification>>,
}

impl FakeServices {
    fn new(observations: Vec<Observation>, publish_results: Vec<bool>) -> Self {
        Self {
            observations: Mutex::new(observations.into()),
            publish_results: Mutex::new(publish_results.into()),
            attempts: Mutex::new(Vec::new()),
        }
    }

    fn attempts(&self) -> Vec<Notification> {
        self.attempts.lock().unwrap().clone()
    }
}

#[async_trait]
impl RuntimeServices for FakeServices {
    async fn fetch(&self, _evaluated_at: DateTime<Utc>) -> anyhow::Result<Observation> {
        self.observations
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| anyhow::anyhow!("no test observation remains"))
    }

    async fn publish(&self, notification: &Notification) -> anyhow::Result<()> {
        self.attempts.lock().unwrap().push(notification.clone());
        if self
            .publish_results
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(true)
        {
            Ok(())
        } else {
            anyhow::bail!("simulated notification failure")
        }
    }
}

fn timestamp(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 11, hour, minute, 0).unwrap()
}

fn config(directory: &TestDirectory) -> Config {
    Config {
        forecast_endpoint: "http://127.0.0.1/weather".into(),
        air_quality_endpoint: "http://127.0.0.1/air-quality".into(),
        ntfy_base_url: "http://127.0.0.1".into(),
        ntfy_topic: "test-topic".into(),
        ntfy_token: "test-token".into(),
        state_path: directory.state_path(),
        ..support::test_config()
    }
}

async fn evaluate_tick<C: Clock, S: RuntimeServices>(
    config: &Config,
    previous: &DecisionState,
    clock: &C,
    services: &S,
) -> anyhow::Result<DecisionState> {
    let store = state::FileStateStore::new(&config.state_path);
    runtime::evaluate_tick(config, previous, clock, services, &store).await
}

#[tokio::test]
async fn outage_episode_sends_once_and_recovery_clears_without_a_recovery_alert() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0); // 08:00 in Coolidge, outside quiet hours
    let mut incomplete = observation(at);
    incomplete.us_aqi = Field::unavailable("fixture AQI gap");
    let services = FakeServices::new(
        vec![incomplete, observation(at + Duration::minutes(15))],
        vec![true],
    );
    let clock = FixedClock(at);

    let first = evaluate_tick(&config, &DecisionState::default(), &clock, &services)
        .await
        .unwrap();
    assert!(first.data_episode.as_ref().unwrap().notification_sent);
    assert_eq!(services.attempts().len(), 1);
    assert!(services.attempts()[0].message.contains("us_aqi"));

    let second_clock = FixedClock(at + Duration::minutes(15));
    let second = evaluate_tick(&config, &first, &second_clock, &services)
        .await
        .unwrap();
    assert_eq!(second.data_episode, None);
    let attempts = services.attempts();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].title, "Weather data problem");
    assert_eq!(attempts[1].recommendation, Some(Recommendation::Open));
}

#[tokio::test]
async fn outage_notification_waits_until_quiet_end_and_is_discarded_if_recovered() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let quiet_at = timestamp(6, 0); // 23:00 in Coolidge
    let mut incomplete = observation(quiet_at);
    incomplete.us_aqi = Field::unavailable("fixture AQI gap");
    let services = FakeServices::new(
        vec![incomplete, observation(timestamp(14, 0))], // 07:00 in Coolidge
        vec![],
    );

    let first = evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(quiet_at),
        &services,
    )
    .await
    .unwrap();
    assert_eq!(services.attempts().len(), 0);
    assert!(!first.data_episode.as_ref().unwrap().notification_sent);

    let second = evaluate_tick(&config, &first, &FixedClock(timestamp(14, 0)), &services)
        .await
        .unwrap();
    assert_eq!(second.data_episode, None);
    assert!(services.attempts().is_empty());
}

#[tokio::test]
async fn outage_alert_is_published_at_quiet_end_if_the_episode_is_still_active() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let quiet_at = timestamp(6, 0);
    let mut first_observation = observation(quiet_at);
    first_observation.us_aqi = Field::unavailable("fixture AQI gap");
    let quiet_end = timestamp(14, 0);
    let mut second_observation = observation(quiet_end);
    second_observation.us_aqi = Field::unavailable("fixture AQI gap");
    let services = FakeServices::new(vec![first_observation, second_observation], vec![true]);

    let first = evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(quiet_at),
        &services,
    )
    .await
    .unwrap();
    assert!(services.attempts().is_empty());

    let second = evaluate_tick(&config, &first, &FixedClock(quiet_end), &services)
        .await
        .unwrap();
    assert_eq!(services.attempts().len(), 1);
    assert_eq!(services.attempts()[0].title, "Weather data problem");
    assert!(second.data_episode.unwrap().notification_sent);
}

#[tokio::test]
async fn quiet_hours_release_only_the_latest_still_applicable_recommendation() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let mut hot = observation(timestamp(13, 45)); // 06:45 in Coolidge
    hot.temperature_f = Field::available(78.0, hot.evaluated_at);
    let current_after_quiet = observation(timestamp(14, 0)); // exactly 07:00
    let services = FakeServices::new(vec![hot, current_after_quiet], vec![true]);
    let previous = DecisionState {
        schema_version: 1,
        last_successfully_published: None,
        ..DecisionState::default()
    };

    let during_quiet = evaluate_tick(
        &config,
        &previous,
        &FixedClock(timestamp(13, 45)),
        &services,
    )
    .await
    .unwrap();
    assert_eq!(during_quiet.last_determined, Some(Recommendation::Close));
    assert!(services.attempts().is_empty());

    let after_quiet = evaluate_tick(
        &config,
        &during_quiet,
        &FixedClock(timestamp(14, 0)),
        &services,
    )
    .await
    .unwrap();
    let attempts = services.attempts();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].recommendation, Some(Recommendation::Open));
    assert_eq!(
        after_quiet.last_successfully_published,
        Some(Recommendation::Open)
    );
}

#[tokio::test]
async fn failed_close_is_replaced_by_the_latest_open_candidate() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let mut hot = observation(at);
    hot.temperature_f = Field::available(78.0, at);
    let services = FakeServices::new(
        vec![hot, observation(at + Duration::minutes(15))],
        vec![false, true],
    );

    let first = evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(at),
        &services,
    )
    .await
    .unwrap();
    assert_eq!(first.last_determined, Some(Recommendation::Close));
    assert_eq!(first.last_successfully_published, None);

    let second = evaluate_tick(
        &config,
        &first,
        &FixedClock(at + Duration::minutes(15)),
        &services,
    )
    .await
    .unwrap();
    let attempts = services.attempts();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].recommendation, Some(Recommendation::Close));
    assert_eq!(attempts[1].recommendation, Some(Recommendation::Open));
    assert_eq!(second.last_determined, Some(Recommendation::Open));
    assert_eq!(
        second.last_successfully_published,
        Some(Recommendation::Open)
    );
}

#[tokio::test]
async fn restarted_state_suppresses_a_recommendation_already_accepted_by_ntfy() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let previous = DecisionState {
        schema_version: 1,
        last_determined: Some(Recommendation::Open),
        last_successfully_published: Some(Recommendation::Open),
        rain_clear_evaluations: 2,
        wind_clear_evaluations: 2,
        counters_updated_at: Some(at - Duration::minutes(15)),
        last_evaluated_at: Some(at - Duration::minutes(15)),
        data_episode: None,
    };
    state::save(&config.state_path, &previous).await.unwrap();
    let restarted = state::load(&config.state_path).await.unwrap();
    let services = FakeServices::new(vec![observation(at)], vec![]);

    let next = evaluate_tick(&config, &restarted, &FixedClock(at), &services)
        .await
        .unwrap();
    assert_eq!(next.last_successfully_published, Some(Recommendation::Open));
    assert!(services.attempts().is_empty());
}

#[tokio::test]
async fn data_problem_and_fresh_close_are_published_independently() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let mut partial_close = observation(at);
    partial_close.temperature_f = Field::available(55.0, at);
    partial_close.us_aqi = Field::unavailable("fixture AQI gap");
    let services = FakeServices::new(vec![partial_close], vec![true, true]);

    let next = evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(at),
        &services,
    )
    .await
    .unwrap();
    let attempts = services.attempts();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].recommendation, None);
    assert_eq!(attempts[1].recommendation, Some(Recommendation::Close));
    assert_eq!(
        next.last_successfully_published,
        Some(Recommendation::Close)
    );
    assert!(next.data_episode.unwrap().notification_sent);
}

#[tokio::test]
async fn an_indeterminate_evaluation_holds_last_determined_state_without_republishing_it() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let previous = DecisionState {
        schema_version: 1,
        last_determined: Some(Recommendation::Close),
        last_successfully_published: Some(Recommendation::Open),
        rain_clear_evaluations: 1,
        wind_clear_evaluations: 1,
        counters_updated_at: Some(at - Duration::minutes(15)),
        last_evaluated_at: Some(at - Duration::minutes(15)),
        data_episode: None,
    };
    let mut incomplete = observation(at);
    incomplete.temperature_f = Field::unavailable("fixture temperature gap");
    let services = FakeServices::new(vec![incomplete], vec![true]);

    let next = evaluate_tick(&config, &previous, &FixedClock(at), &services)
        .await
        .unwrap();
    assert_eq!(next.last_determined, Some(Recommendation::Close));
    assert_eq!(next.last_successfully_published, Some(Recommendation::Open));
    let attempts = services.attempts();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].recommendation, None);
    assert_eq!(attempts[0].title, "Weather data problem");
}

#[tokio::test]
async fn repeated_failure_retries_the_current_candidate_then_records_success() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let previous = DecisionState {
        schema_version: 1,
        rain_clear_evaluations: 2,
        wind_clear_evaluations: 2,
        counters_updated_at: Some(at - Duration::minutes(15)),
        ..DecisionState::default()
    };
    let services = FakeServices::new(
        vec![observation(at), observation(at + Duration::minutes(15))],
        vec![false, true],
    );

    let first = evaluate_tick(&config, &previous, &FixedClock(at), &services)
        .await
        .unwrap();
    assert_eq!(first.last_successfully_published, None);
    let second = evaluate_tick(
        &config,
        &first,
        &FixedClock(at + Duration::minutes(15)),
        &services,
    )
    .await
    .unwrap();
    assert_eq!(services.attempts().len(), 2);
    assert_eq!(
        second.last_successfully_published,
        Some(Recommendation::Open)
    );
}

#[test]
fn stored_episode_shape_includes_persistent_sent_flag() {
    let episode = DataEpisode {
        started_at: timestamp(15, 0),
        unavailable_fields: vec!["us_aqi".into()],
        notification_sent: true,
    };
    let encoded = serde_json::to_string(&episode).unwrap();
    let decoded: DataEpisode = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, episode);
}

#[derive(Default)]
struct MemoryStore {
    saves: Mutex<Vec<DecisionState>>,
    fail_on: Option<usize>,
}
#[async_trait]
impl state::StateStore for MemoryStore {
    async fn load(&self) -> anyhow::Result<DecisionState> {
        Ok(self
            .saves
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default())
    }
    async fn save(&self, value: &DecisionState) -> anyhow::Result<()> {
        let mut saves = self.saves.lock().unwrap();
        if self.fail_on == Some(saves.len() + 1) {
            anyhow::bail!("simulated storage failure");
        }
        saves.push(value.clone());
        Ok(())
    }
}
struct AdvancingClock(Mutex<VecDeque<DateTime<Utc>>>);
impl Clock for AdvancingClock {
    fn now(&self) -> DateTime<Utc> {
        let mut times = self.0.lock().unwrap();
        if times.len() > 1 {
            times.pop_front().unwrap()
        } else {
            *times.front().unwrap()
        }
    }
}
fn partial_close(at: DateTime<Utc>) -> Observation {
    let mut obs = observation(at);
    obs.temperature_f = Field::available(80.0, at);
    obs.us_aqi = Field::unavailable("fixture gap");
    obs
}

#[tokio::test]
async fn failed_initial_save_prevents_all_sends() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let services = FakeServices::new(vec![partial_close(at)], vec![]);
    let store = MemoryStore {
        fail_on: Some(1),
        ..Default::default()
    };
    assert!(runtime::evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(at),
        &services,
        &store
    )
    .await
    .is_err());
    assert!(services.attempts().is_empty());
}
#[tokio::test]
async fn failed_acknowledgement_save_prevents_second_send() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let services = FakeServices::new(vec![partial_close(at)], vec![true]);
    let store = MemoryStore {
        fail_on: Some(2),
        ..Default::default()
    };
    assert!(runtime::evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(at),
        &services,
        &store
    )
    .await
    .is_err());
    assert_eq!(services.attempts().len(), 1);
    assert!(
        !store.saves.lock().unwrap()[0]
            .data_episode
            .as_ref()
            .unwrap()
            .notification_sent
    );
}
#[tokio::test]
async fn failed_outage_publish_does_not_block_close() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let services = FakeServices::new(vec![partial_close(at)], vec![false, true]);
    let store = MemoryStore::default();
    let result = runtime::evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(at),
        &services,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(services.attempts().len(), 2);
    assert!(!result.data_episode.unwrap().notification_sent);
    assert_eq!(
        result.last_successfully_published,
        Some(Recommendation::Close)
    );
    assert_eq!(store.saves.lock().unwrap().len(), 2);
}
#[tokio::test]
async fn quiet_start_during_fetch_suppresses_all_sends() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let before = timestamp(5, 0) - Duration::seconds(1); // 21:59:59 Phoenix on the previous day
    let after = before + Duration::seconds(2);
    let clock = AdvancingClock(Mutex::new(vec![before, after].into()));
    let services = FakeServices::new(vec![partial_close(before)], vec![]);
    let store = MemoryStore::default();
    let result = runtime::evaluate_tick(
        &config,
        &DecisionState::default(),
        &clock,
        &services,
        &store,
    )
    .await
    .unwrap();
    assert!(services.attempts().is_empty());
    assert_eq!(result.last_evaluated_at, Some(before));
    assert_eq!(store.saves.lock().unwrap().len(), 1);
}
#[tokio::test]
async fn quiet_start_after_first_send_suppresses_second() {
    let directory = TestDirectory::new();
    let config = config(&directory);
    let before = timestamp(5, 0) - Duration::seconds(1);
    let after = before + Duration::seconds(2);
    let clock = AdvancingClock(Mutex::new(vec![before, before, after].into()));
    let services = FakeServices::new(vec![partial_close(before)], vec![true]);
    let store = MemoryStore::default();
    let result = runtime::evaluate_tick(
        &config,
        &DecisionState::default(),
        &clock,
        &services,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(services.attempts().len(), 1);
    assert!(result.data_episode.unwrap().notification_sent);
    assert_eq!(result.last_successfully_published, None);
}

struct RedirectServices {
    observation: Observation,
    client: window_weather_notifications::notify::NtfyClient,
}
#[async_trait]
impl RuntimeServices for RedirectServices {
    async fn fetch(&self, _: DateTime<Utc>) -> anyhow::Result<Observation> {
        Ok(self.observation.clone())
    }
    async fn publish(&self, notification: &Notification) -> anyhow::Result<()> {
        self.client.publish(notification).await
    }
}
#[tokio::test]
async fn redirect_does_not_acknowledge_recommendation() {
    let directory = TestDirectory::new();
    let mut config = config(&directory);
    let server = support::http::Server::start(
        "302 Found",
        vec![("Location", "http://127.0.0.1:1/unused")],
        String::new(),
        std::time::Duration::ZERO,
    )
    .await;
    config.ntfy_base_url = server.url();
    let at = timestamp(15, 0);
    let mut hot = observation(at);
    hot.temperature_f = Field::available(80.0, at);
    let services = RedirectServices {
        observation: hot,
        client: window_weather_notifications::notify::NtfyClient::new(&config).unwrap(),
    };
    let store = MemoryStore::default();
    let result = runtime::evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(at),
        &services,
        &store,
    )
    .await
    .unwrap();
    server.join().await;
    assert_eq!(result.last_determined, Some(Recommendation::Close));
    assert_eq!(result.last_successfully_published, None);
    assert_eq!(store.saves.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn successful_delivery_checkpoint_suppresses_retry_after_reload() {
    use state::StateStore;
    let directory = TestDirectory::new();
    let config = config(&directory);
    let at = timestamp(15, 0);
    let mut hot = observation(at);
    hot.temperature_f = Field::available(80.0, at);
    let services = FakeServices::new(vec![hot.clone(), hot], vec![true]);
    let store = MemoryStore::default();
    runtime::evaluate_tick(
        &config,
        &DecisionState::default(),
        &FixedClock(at),
        &services,
        &store,
    )
    .await
    .unwrap();
    let reloaded = store.load().await.unwrap();
    assert_eq!(
        reloaded.last_successfully_published,
        Some(Recommendation::Close)
    );
    runtime::evaluate_tick(&config, &reloaded, &FixedClock(at), &services, &store)
        .await
        .unwrap();
    assert_eq!(services.attempts().len(), 1);
}

async fn scripted_server(
    responses: Vec<(u16, String)>,
    detect_extra: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> (
    String,
    tokio::task::JoinHandle<(Vec<support::http::CapturedRequest>, bool)>,
) {
    use tokio::{io::AsyncWriteExt, net::TcpListener};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (status, body) in responses {
            let (mut stream, _) =
                tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .expect("fixture accept timeout")
                    .unwrap();
            requests.push(support::http::read_request(&mut stream).await);
            let response = format!(
                "HTTP/1.1 {status} Mock\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
        let extra = if let Some(finished) = detect_extra {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while !finished.load(std::sync::atomic::Ordering::Acquire) {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("lifecycle completion timeout");
            tokio::time::timeout(std::time::Duration::from_millis(300), listener.accept())
                .await
                .is_ok()
        } else {
            false
        };
        (requests, extra)
    });
    (url, task)
}

#[tokio::test]
async fn offline_http_lifecycle_persists_alerts_and_recovers_after_restart() {
    use serde_json::json;
    use state::StateStore;
    let directory = TestDirectory::new();
    let weather = |temperature| {
        json!({
        "current": {"time":"2026-12-11T15:00", "temperature_2m":temperature, "precipitation":0, "wind_speed_10m":4, "wind_gusts_10m":8},
        "hourly": {"time":["2026-12-11T16:00", "2026-12-11T17:00"], "precipitation_probability":[10,10]}
    }).to_string()
    };
    let air = json!({"hourly":{"time":["2026-12-11T15:00"],"us_aqi":[35]}}).to_string();
    let (weather_url, weather_task) = scripted_server(
        vec![
            (200, weather(68)),
            (200, weather(68)),
            (200, weather(80)),
            (200, weather(80)),
        ],
        None,
    )
    .await;
    let (air_url, air_task) = scripted_server(
        vec![
            (200, air.clone()),
            (200, air.clone()),
            (503, "{}".into()),
            (200, air),
        ],
        None,
    )
    .await;
    let lifecycle_finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (ntfy_url, ntfy_task) = scripted_server(
        vec![
            (200, String::new()),
            (200, String::new()),
            (200, String::new()),
        ],
        Some(lifecycle_finished.clone()),
    )
    .await;
    let mut config = config(&directory);
    config.forecast_endpoint = format!("{weather_url}/forecast");
    config.air_quality_endpoint = format!("{air_url}/air");
    config.ntfy_base_url = ntfy_url;
    config.ntfy_token = "dummy-lifecycle-token".into();
    config.ntfy_topic = "dummy-lifecycle-topic".into();
    let services = runtime::HttpServices::new(&config).unwrap();
    let store = state::FileStateStore::new(&config.state_path);
    let start = timestamp(15, 0);
    let mut current = store.load().await.unwrap();
    for step in 0..3 {
        let at = start + Duration::minutes(step * 15);
        current = runtime::evaluate_tick(&config, &current, &FixedClock(at), &services, &store)
            .await
            .unwrap();
    }
    assert_eq!(
        current.last_successfully_published,
        Some(Recommendation::Close)
    );
    assert!(current.data_episode.as_ref().unwrap().notification_sent);
    let persisted: serde_json::Value =
        serde_json::from_slice(&tokio::fs::read(&config.state_path).await.unwrap()).unwrap();
    assert_eq!(persisted["last_successfully_published"], "close");
    assert_eq!(persisted["data_episode"]["notification_sent"], true);
    assert_eq!(
        persisted["data_episode"]["unavailable_fields"],
        json!(["us_aqi"])
    );
    let restarted = store.load().await.unwrap();
    assert_eq!(restarted, current);
    let services = runtime::HttpServices::new(&config).unwrap();
    let recovered = runtime::evaluate_tick(
        &config,
        &restarted,
        &FixedClock(start + Duration::minutes(45)),
        &services,
        &store,
    )
    .await
    .unwrap();
    assert!(recovered.data_episode.is_none());
    assert_eq!(
        recovered.last_successfully_published,
        Some(Recommendation::Close)
    );
    let recovered_json: serde_json::Value =
        serde_json::from_slice(&tokio::fs::read(&config.state_path).await.unwrap()).unwrap();
    assert!(recovered_json["data_episode"].is_null());
    let (weather_requests, _) = weather_task.await.unwrap();
    let (air_requests, _) = air_task.await.unwrap();
    assert_eq!(weather_requests.len(), 4);
    assert_eq!(air_requests.len(), 4);
    assert!(weather_requests
        .iter()
        .all(|request| request.raw.starts_with("GET /forecast?")));
    assert!(air_requests
        .iter()
        .all(|request| request.raw.starts_with("GET /air?")));
    lifecycle_finished.store(true, std::sync::atomic::Ordering::Release);
    let (messages, extra) = ntfy_task.await.unwrap();
    assert!(!extra, "recovery must not send an additional notification");
    let titles: Vec<_> = messages
        .iter()
        .map(|request| request.header("title").unwrap())
        .collect();
    assert_eq!(
        titles,
        [
            "Window recommendation: OPEN",
            "Weather data problem",
            "Window recommendation: CLOSE"
        ]
    );
    for request in messages {
        assert!(request.raw.starts_with("POST /dummy-lifecycle-topic "));
        assert_eq!(
            request.header("authorization"),
            Some("Bearer dummy-lifecycle-token")
        );
        assert!(request.body.contains("Coolidge"));
    }
}
