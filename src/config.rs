use std::str::FromStr;

use anyhow::{bail, Context, Result};
use chrono_tz::Tz;
use reqwest::Url;

use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thresholds {
    pub close_below_temperature_f: f64,
    pub close_above_temperature_f: f64,
    pub open_min_temperature_f: f64,
    pub open_max_temperature_f: f64,
    pub close_precipitation_mm: f64,
    pub close_precipitation_probability_pct: f64,
    pub close_wind_mph: f64,
    pub close_wind_gust_mph: f64,
    pub close_us_aqi: u16,
    pub open_us_aqi: u16,
}

/// Runtime configuration. Secrets must never be included in tracing output.
#[derive(Clone)]
pub struct Config {
    pub latitude: f64,
    pub longitude: f64,
    pub location_name: String,
    pub timezone: Tz,
    pub poll_interval_seconds: u64,
    pub quiet_start_hour: u8,
    pub quiet_end_hour: u8,
    pub max_observation_age_seconds: u64,
    pub forecast_endpoint: String,
    pub air_quality_endpoint: String,
    pub ntfy_base_url: String,
    pub ntfy_topic: String,
    pub ntfy_token: String,
    pub state_path: String,
    pub thresholds: Thresholds,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Config")
            .field("latitude", &self.latitude)
            .field("longitude", &self.longitude)
            .field("location_name", &self.location_name)
            .field("timezone", &self.timezone)
            .field("poll_interval_seconds", &self.poll_interval_seconds)
            .field("quiet_start_hour", &self.quiet_start_hour)
            .field("quiet_end_hour", &self.quiet_end_hour)
            .field(
                "max_observation_age_seconds",
                &self.max_observation_age_seconds,
            )
            .field("forecast_endpoint", &"[configured]")
            .field("air_quality_endpoint", &"[configured]")
            .field("ntfy_base_url", &"[configured]")
            .field("ntfy_topic", &self.ntfy_topic)
            .field("ntfy_token", &"[REDACTED]")
            .field("state_path", &self.state_path)
            .field("thresholds", &self.thresholds)
            .finish()
    }
}

impl Config {
    /// Read application settings from process environment variables.
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    fn from_lookup<F>(get: F) -> Result<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        let latitude: f64 = parse(&get, "LATITUDE", "34.052235")?;
        let longitude: f64 = parse(&get, "LONGITUDE", "-118.243683")?;
        let location_name = value(&get, "LOCATION_NAME", "Los Angeles");
        let timezone = value(&get, "TIMEZONE", "America/Los_Angeles")
            .parse::<Tz>()
            .map_err(|_| anyhow::anyhow!("TIMEZONE must be a valid IANA time zone"))?;
        let poll_interval_seconds: u64 = parse(&get, "POLL_INTERVAL_SECONDS", "900")?;
        let quiet_start_hour: u8 = parse(&get, "QUIET_HOURS_START", "22")?;
        let quiet_end_hour: u8 = parse(&get, "QUIET_HOURS_END", "7")?;
        let max_observation_age_seconds: u64 = parse(&get, "MAX_OBSERVATION_AGE_SECONDS", "3600")?;
        let forecast_endpoint = value(
            &get,
            "OPEN_METEO_FORECAST_URL",
            "https://api.open-meteo.com/v1/forecast",
        );
        let air_quality_endpoint = value(
            &get,
            "OPEN_METEO_AIR_QUALITY_URL",
            "https://air-quality-api.open-meteo.com/v1/air-quality",
        );
        let ntfy_base_url = value(&get, "NTFY_BASE_URL", "http://ntfy:80");
        let ntfy_topic = value(&get, "NTFY_TOPIC", "");
        let ntfy_token = value(&get, "NTFY_TOKEN", "");
        let state_path = value(&get, "STATE_PATH", "/data/state.json");

        let thresholds = Thresholds {
            close_below_temperature_f: parse(&get, "CLOSE_BELOW_TEMPERATURE_F", "58")?,
            close_above_temperature_f: parse(&get, "CLOSE_ABOVE_TEMPERATURE_F", "77")?,
            open_min_temperature_f: parse(&get, "OPEN_MIN_TEMPERATURE_F", "60")?,
            open_max_temperature_f: parse(&get, "OPEN_MAX_TEMPERATURE_F", "75")?,
            close_precipitation_mm: parse(&get, "CLOSE_PRECIPITATION_MM", "0")?,
            close_precipitation_probability_pct: parse(
                &get,
                "CLOSE_PRECIPITATION_PROBABILITY_PCT",
                "50",
            )?,
            close_wind_mph: parse(&get, "CLOSE_WIND_MPH", "20")?,
            close_wind_gust_mph: parse(&get, "CLOSE_WIND_GUST_MPH", "30")?,
            close_us_aqi: parse(&get, "CLOSE_US_AQI", "101")?,
            open_us_aqi: parse(&get, "OPEN_US_AQI", "90")?,
        };

        let config = Self {
            latitude,
            longitude,
            location_name,
            timezone,
            poll_interval_seconds,
            quiet_start_hour,
            quiet_end_hour,
            max_observation_age_seconds,
            forecast_endpoint,
            air_quality_endpoint,
            ntfy_base_url,
            ntfy_topic,
            ntfy_token,
            state_path,
            thresholds,
        };
        config.validate()?;
        Ok(config)
    }
}

fn value<F>(get: &F, name: &str, default: &str) -> String
where
    F: Fn(&str) -> Option<String>,
{
    get(name).unwrap_or_else(|| default.to_owned())
}

fn parse<F, T>(get: &F, name: &str, default: &str) -> Result<T>
where
    F: Fn(&str) -> Option<String>,
    T: FromStr,
{
    let raw = value(get, name, default);
    raw.parse::<T>()
        .map_err(|_| anyhow::anyhow!("{name} has an invalid value"))
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if !self.latitude.is_finite() || !(-90.0..=90.0).contains(&self.latitude) {
            bail!("LATITUDE must be finite and between -90 and 90");
        }
        if !self.longitude.is_finite() || !(-180.0..=180.0).contains(&self.longitude) {
            bail!("LONGITUDE must be finite and between -180 and 180");
        }
        if self.location_name.trim().is_empty() {
            bail!("LOCATION_NAME must not be empty");
        }
        if self.poll_interval_seconds == 0 || self.poll_interval_seconds > 31_536_000 {
            bail!("POLL_INTERVAL_SECONDS must be positive and no longer than one year");
        }
        if self.quiet_start_hour > 23
            || self.quiet_end_hour > 23
            || self.quiet_start_hour == self.quiet_end_hour
        {
            bail!("quiet-hour boundaries must be distinct hours from 0 through 23");
        }
        if self.max_observation_age_seconds == 0 || self.max_observation_age_seconds > 3600 {
            bail!("MAX_OBSERVATION_AGE_SECONDS must be between 1 and 3600");
        }
        parse_http_url("OPEN_METEO_FORECAST_URL", &self.forecast_endpoint)?;
        parse_http_url("OPEN_METEO_AIR_QUALITY_URL", &self.air_quality_endpoint)?;
        parse_http_url("NTFY_BASE_URL", &self.ntfy_base_url)?;
        if self.ntfy_topic.trim().is_empty() {
            bail!("NTFY_TOPIC must not be empty");
        }
        if self.ntfy_token.trim().is_empty() {
            bail!("NTFY_TOKEN must not be empty");
        }
        if self.state_path.trim().is_empty() {
            bail!("STATE_PATH must not be empty");
        }

        HeaderValue::from_str(&format!("Bearer {}", self.ntfy_token))
            .map_err(|_| anyhow::anyhow!("NTFY_TOKEN must be a valid HTTP header value"))?;
        self.thresholds.validate()
    }
}

impl Thresholds {
    pub fn validate(&self) -> Result<()> {
        let temperature_thresholds = [
            self.close_below_temperature_f,
            self.open_min_temperature_f,
            self.open_max_temperature_f,
            self.close_above_temperature_f,
        ];
        if temperature_thresholds
            .iter()
            .any(|value| !value.is_finite())
            || !(self.close_below_temperature_f < self.open_min_temperature_f
                && self.open_min_temperature_f <= self.open_max_temperature_f
                && self.open_max_temperature_f < self.close_above_temperature_f)
        {
            bail!(
                "temperature thresholds must satisfy close-low < open-min <= open-max < close-high"
            );
        }
        if !self.close_precipitation_mm.is_finite() || self.close_precipitation_mm < 0.0 {
            bail!("CLOSE_PRECIPITATION_MM must be finite and nonnegative");
        }
        if !self.close_precipitation_probability_pct.is_finite()
            || !(0.0..=100.0).contains(&self.close_precipitation_probability_pct)
        {
            bail!("CLOSE_PRECIPITATION_PROBABILITY_PCT must be between 0 and 100");
        }
        if !self.close_wind_mph.is_finite()
            || !self.close_wind_gust_mph.is_finite()
            || self.close_wind_mph <= 0.0
            || self.close_wind_gust_mph <= 0.0
        {
            bail!("wind thresholds must be finite and positive");
        }
        if self.open_us_aqi >= self.close_us_aqi || self.close_us_aqi > 500 {
            bail!("AQI thresholds must satisfy open AQI < close AQI <= 500");
        }
        Ok(())
    }
}

pub(crate) fn parse_http_url(name: &str, raw: &str) -> Result<Url> {
    let url = Url::parse(raw).with_context(|| format!("{name} must be a valid HTTP URL"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        bail!("{name} must be a valid HTTP URL");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("{name} must not include embedded credentials");
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::Config;

    fn settings() -> HashMap<String, String> {
        HashMap::from([
            ("NTFY_TOPIC".into(), "windows".into()),
            ("NTFY_TOKEN".into(), "local-test-token".into()),
        ])
    }

    fn load(settings: &HashMap<String, String>) -> anyhow::Result<Config> {
        Config::from_lookup(|name| settings.get(name).cloned())
    }

    #[test]
    fn defaults_match_the_plan() {
        let config = load(&settings()).unwrap();
        assert_eq!(config.latitude, 34.052235);
        assert_eq!(config.longitude, -118.243683);
        assert_eq!(config.location_name, "Los Angeles");
        assert_eq!(config.timezone.name(), "America/Los_Angeles");
        assert_eq!(config.poll_interval_seconds, 900);
        assert_eq!(config.quiet_start_hour, 22);
        assert_eq!(config.quiet_end_hour, 7);
        assert_eq!(config.max_observation_age_seconds, 3600);
        assert_eq!(config.thresholds.close_below_temperature_f, 58.0);
        assert_eq!(config.thresholds.close_above_temperature_f, 77.0);
        assert_eq!(config.thresholds.open_min_temperature_f, 60.0);
        assert_eq!(config.thresholds.open_max_temperature_f, 75.0);
        assert_eq!(config.thresholds.close_precipitation_probability_pct, 50.0);
        assert_eq!(config.thresholds.close_wind_mph, 20.0);
        assert_eq!(config.thresholds.close_wind_gust_mph, 30.0);
        assert_eq!(config.thresholds.close_us_aqi, 101);
        assert_eq!(config.thresholds.open_us_aqi, 90);
    }

    #[test]
    fn rejects_location_range_and_non_finite_errors_without_echoing_values() {
        let mut values = settings();
        values.insert("LATITUDE".into(), "91".into());
        let error = load(&values).unwrap_err().to_string();
        assert!(error.contains("LATITUDE"));
        assert!(!error.contains("91"));

        values.insert("LATITUDE".into(), "NaN".into());
        assert!(load(&values).is_err());
        values.insert("LATITUDE".into(), "32".into());
        values.insert("LONGITUDE".into(), "-181".into());
        assert!(load(&values).unwrap_err().to_string().contains("LONGITUDE"));
    }

    #[test]
    fn rejects_missing_topic_or_token_and_invalid_time_zone() {
        let mut values = settings();
        values.remove("NTFY_TOKEN");
        assert!(load(&values)
            .unwrap_err()
            .to_string()
            .contains("NTFY_TOKEN"));
        values.insert("NTFY_TOKEN".into(), "test-token".into());
        values.remove("NTFY_TOPIC");
        assert!(load(&values)
            .unwrap_err()
            .to_string()
            .contains("NTFY_TOPIC"));
        values.insert("NTFY_TOPIC".into(), "windows".into());
        values.insert("TIMEZONE".into(), "Mars/Olympus".into());
        assert!(load(&values).unwrap_err().to_string().contains("TIMEZONE"));
    }

    #[test]
    fn rejects_bad_intervals_quiet_hours_and_threshold_ordering() {
        let mut values = settings();
        values.insert("POLL_INTERVAL_SECONDS".into(), "0".into());
        assert!(load(&values)
            .unwrap_err()
            .to_string()
            .contains("POLL_INTERVAL_SECONDS"));
        values.remove("POLL_INTERVAL_SECONDS");
        values.insert("QUIET_HOURS_START".into(), "7".into());
        assert!(load(&values)
            .unwrap_err()
            .to_string()
            .contains("quiet-hour"));
        values.remove("QUIET_HOURS_START");
        values.insert("OPEN_MAX_TEMPERATURE_F".into(), "80".into());
        assert!(load(&values)
            .unwrap_err()
            .to_string()
            .contains("temperature thresholds"));
    }

    #[test]
    fn rejects_empty_topic_token_and_embedded_url_credentials() {
        let mut values = settings();
        values.insert("NTFY_TOPIC".into(), "  ".into());
        assert!(load(&values)
            .unwrap_err()
            .to_string()
            .contains("NTFY_TOPIC"));
        values.insert("NTFY_TOPIC".into(), "windows".into());
        values.insert("NTFY_TOKEN".into(), "  ".into());
        assert!(load(&values)
            .unwrap_err()
            .to_string()
            .contains("NTFY_TOKEN"));
        values.insert("NTFY_TOKEN".into(), "test-token".into());
        values.insert(
            "NTFY_BASE_URL".into(),
            "https://user:secret@example.com".into(),
        );
        let error = load(&values).unwrap_err().to_string();
        assert!(error.contains("NTFY_BASE_URL"));
        assert!(!error.contains("secret"));
    }

    #[test]
    fn rejects_newline_token_without_exposing_it() {
        let mut values = settings();
        values.insert("NTFY_TOKEN".into(), "dummy-secret\ninjected".into());
        let error = format!("{:#}", load(&values).unwrap_err());
        assert!(error.contains("NTFY_TOKEN"));
        assert!(!error.contains("dummy-secret"));
        assert!(!error.contains("injected"));
    }

    #[test]
    fn config_debug_redacts_token_and_endpoint_values() {
        let mut values = settings();
        values.insert("NTFY_TOKEN".into(), "private-test-token".into());
        values.insert(
            "NTFY_BASE_URL".into(),
            "https://private.example.invalid/private-path".into(),
        );
        let rendered = format!("{:?}", load(&values).unwrap());
        assert!(!rendered.contains("private-test-token"));
        assert!(!rendered.contains("private.example.invalid"));
        assert!(rendered.contains("[REDACTED]"));
    }
}
