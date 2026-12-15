#![allow(dead_code)]
pub mod http;
use chrono::{Duration, Utc};
use chrono_tz::America::Phoenix;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use window_weather_notifications::{Config, Field, Observation, Thresholds};
pub fn default_thresholds() -> Thresholds {
    Thresholds {
        close_below_temperature_f: 58.0,
        close_above_temperature_f: 77.0,
        open_min_temperature_f: 60.0,
        open_max_temperature_f: 75.0,
        close_precipitation_mm: 0.0,
        close_precipitation_probability_pct: 50.0,
        close_wind_mph: 20.0,
        close_wind_gust_mph: 30.0,
        close_us_aqi: 101,
        open_us_aqi: 90,
    }
}
pub fn test_config() -> Config {
    let config = Config {
        latitude: 32.977839,
        longitude: -111.517624,
        location_name: "Coolidge".into(),
        timezone: Phoenix,
        poll_interval_seconds: 900,
        quiet_start_hour: 22,
        quiet_end_hour: 7,
        max_observation_age_seconds: 3600,
        forecast_endpoint: "http://localhost/weather".into(),
        air_quality_endpoint: "http://localhost/air-quality".into(),
        ntfy_base_url: "http://localhost".into(),
        ntfy_topic: "windows".into(),
        ntfy_token: "test-only-token".into(),
        state_path: "state.json".into(),
        thresholds: default_thresholds(),
    };
    config.validate().expect("valid test configuration");
    config
}

pub fn clear_observation(at: chrono::DateTime<Utc>) -> Observation {
    Observation {
        evaluated_at: at,
        temperature_f: Field::available(68.0, at),
        precipitation_mm: Field::available(0.0, at),
        wind_mph: Field::available(4.0, at),
        wind_gust_mph: Field::available(8.0, at),
        precipitation_probability_pct: Field::forecast(10.0, at, at + Duration::hours(1)),
        us_aqi: Field::available(35, at),
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);
pub struct TestDirectory(PathBuf);
impl TestDirectory {
    pub fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("window-weather-test-{}-{n}", std::process::id()));
        std::fs::create_dir(&p).expect("create test directory");
        Self(p)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn state_path(&self) -> String {
        self.0.join("state.json").to_string_lossy().into_owned()
    }
}
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
