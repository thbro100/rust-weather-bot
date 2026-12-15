use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Duration as ChronoDuration, NaiveDateTime, Utc};
use reqwest::{Client, Url};
use serde_json::Value;

use crate::{Config, Field, Observation};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const FORECAST_HOURS: &str = "3";
struct NormalizedWeather {
    temperature_f: Field<f64>,
    precipitation_mm: Field<f64>,
    wind_mph: Field<f64>,
    wind_gust_mph: Field<f64>,
    precipitation_probability_pct: Field<f64>,
}
impl NormalizedWeather {
    fn unavailable(reason: &str) -> Self {
        let field = || Field::unavailable(format!("weather: {reason}"));
        Self {
            temperature_f: field(),
            precipitation_mm: field(),
            wind_mph: field(),
            wind_gust_mph: field(),
            precipitation_probability_pct: field(),
        }
    }
}

pub struct WeatherClient {
    client: Client,
    forecast_url: Url,
    air_quality_url: Url,
    latitude: f64,
    longitude: f64,
}
impl WeatherClient {
    pub fn new(config: &Config) -> Result<Self> {
        Ok(Self {
            client: Client::builder().timeout(REQUEST_TIMEOUT).build()?,
            forecast_url: crate::config::parse_http_url(
                "OPEN_METEO_FORECAST_URL",
                &config.forecast_endpoint,
            )?,
            air_quality_url: crate::config::parse_http_url(
                "OPEN_METEO_AIR_QUALITY_URL",
                &config.air_quality_endpoint,
            )?,
            latitude: config.latitude,
            longitude: config.longitude,
        })
    }
    /// Fetch each provider independently and preserve usable fields.
    pub async fn fetch(&self, evaluated_at: DateTime<Utc>) -> Result<Observation> {
        let weather_query = [
            ("latitude", self.latitude.to_string()),
            ("longitude", self.longitude.to_string()),
            (
                "current",
                "temperature_2m,precipitation,wind_speed_10m,wind_gusts_10m".to_owned(),
            ),
            ("hourly", "precipitation_probability".to_owned()),
            ("temperature_unit", "fahrenheit".to_owned()),
            ("wind_speed_unit", "mph".to_owned()),
            ("timezone", "GMT".to_owned()),
            ("forecast_hours", FORECAST_HOURS.to_owned()),
        ];
        let air_query = [
            ("latitude", self.latitude.to_string()),
            ("longitude", self.longitude.to_string()),
            ("hourly", "us_aqi".to_owned()),
            ("timezone", "GMT".to_owned()),
            ("forecast_hours", FORECAST_HOURS.to_owned()),
        ];
        let (weather, air_quality) = tokio::join!(
            request_json(&self.client, &self.forecast_url, &weather_query),
            request_json(&self.client, &self.air_quality_url, &air_query),
        );
        let weather = match weather {
            Ok(payload) => normalize_weather(&payload, evaluated_at),
            Err(reason) => NormalizedWeather::unavailable(&reason),
        };
        let us_aqi = match air_quality {
            Ok(payload) => normalize_aqi(&payload, evaluated_at),
            Err(reason) => Field::unavailable(format!("air quality: {reason}")),
        };
        Ok(Observation {
            evaluated_at,
            temperature_f: weather.temperature_f,
            precipitation_mm: weather.precipitation_mm,
            wind_mph: weather.wind_mph,
            wind_gust_mph: weather.wind_gust_mph,
            precipitation_probability_pct: weather.precipitation_probability_pct,
            us_aqi,
        })
    }
}

async fn request_json(
    client: &Client,
    endpoint: &Url,
    query: &[(&str, String)],
) -> Result<Value, String> {
    let mut url = endpoint.clone();
    url.query_pairs_mut()
        .extend_pairs(query.iter().map(|(key, value)| (*key, value)));

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "request failed or timed out".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "provider returned HTTP {}",
            response.status().as_u16()
        ));
    }
    response
        .json::<Value>()
        .await
        .map_err(|_| "provider returned invalid JSON".to_owned())
}

fn normalize_weather(payload: &Value, evaluated_at: DateTime<Utc>) -> NormalizedWeather {
    let current = payload.get("current").and_then(Value::as_object);
    let current_time = current
        .and_then(|object| object.get("time"))
        .and_then(Value::as_str)
        .and_then(parse_provider_time);

    let current_field = |key: &str, label: &str| match (current, current_time) {
        (None, _) => Field::unavailable("current object missing or invalid"),
        (Some(object), Some(timestamp)) => object
            .get(key)
            .and_then(finite_number)
            .map(|value| Field::available(value, timestamp))
            .unwrap_or_else(|| Field::unavailable(format!("{label} missing or invalid"))),
        (_, None) => Field::unavailable("current timestamp missing or invalid"),
    };

    let probability = normalize_precipitation_probability(payload, evaluated_at);

    NormalizedWeather {
        temperature_f: current_field("temperature_2m", "temperature"),
        precipitation_mm: current_field("precipitation", "precipitation"),
        wind_mph: current_field("wind_speed_10m", "sustained wind"),
        wind_gust_mph: current_field("wind_gusts_10m", "wind gusts"),
        precipitation_probability_pct: probability,
    }
}

/// Open-Meteo labels hourly precipitation probability as applying to the
/// preceding hour. A value timestamped `t` therefore covers `(t - 1h, t]`.
/// Select all buckets overlapping `(now, now + 1h]`, require continuous full
/// horizon coverage, and return the maximum probability among those buckets.
fn normalize_precipitation_probability(payload: &Value, now: DateTime<Utc>) -> Field<f64> {
    let (times, values) = match hourly_series(payload, "precipitation_probability") {
        Ok(series) => series,
        Err(reason) => return Field::unavailable(reason),
    };

    let horizon_end = now + ChronoDuration::hours(1);
    let mut buckets = Vec::with_capacity(times.len());
    for (time, value) in times.iter().zip(values) {
        let Some(time) = time.as_str().and_then(parse_provider_time) else {
            return Field::unavailable("hourly timestamp missing or invalid");
        };
        let interval_start = time - ChronoDuration::hours(1);
        if time > now && interval_start < horizon_end {
            let Some(probability) = value
                .as_f64()
                .filter(|number| number.is_finite() && (0.0..=100.0).contains(number))
            else {
                return Field::unavailable(
                    "overlapping precipitation probability missing or invalid",
                );
            };
            buckets.push((interval_start, time, probability));
        }
    }

    buckets.sort_by_key(|(start, _, _)| *start);
    let mut covered_until = now;
    let mut maximum = None::<f64>;
    for (start, end, probability) in buckets {
        if start > covered_until {
            return Field::unavailable("precipitation probability horizon has a gap");
        }
        if end <= covered_until {
            continue;
        }
        maximum = Some(maximum.map_or(probability, |value| value.max(probability)));
        covered_until = end;
        if covered_until >= horizon_end {
            break;
        }
    }

    if covered_until < horizon_end {
        return Field::unavailable("precipitation probability does not cover the next hour");
    }

    maximum.map_or_else(
        || Field::unavailable("no precipitation probability bucket overlaps the next hour"),
        |probability| Field::forecast(probability, now, horizon_end),
    )
}

fn normalize_aqi(payload: &Value, evaluated_at: DateTime<Utc>) -> Field<u16> {
    let (times, values) = match hourly_series(payload, "us_aqi") {
        Ok(series) => series,
        Err(reason) => return Field::unavailable(reason),
    };

    let mut latest = None::<(DateTime<Utc>, &Value)>;
    for (time, value) in times.iter().zip(values) {
        let Some(time) = time.as_str().and_then(parse_provider_time) else {
            return Field::unavailable("AQI timestamp missing or invalid");
        };
        if time <= evaluated_at && latest.is_none_or(|(latest_time, _)| time > latest_time) {
            latest = Some((time, value));
        }
    }

    match latest {
        Some((timestamp, value)) => finite_aqi(value)
            .map(|aqi| Field::available(aqi, timestamp))
            .unwrap_or_else(|| Field::unavailable("latest US AQI missing or invalid")),
        None => Field::unavailable("no AQI timestamp at or before evaluation time"),
    }
}

fn hourly_series<'a>(
    payload: &'a Value,
    variable: &str,
) -> Result<(&'a [Value], &'a [Value]), &'static str> {
    let hourly = payload
        .get("hourly")
        .and_then(Value::as_object)
        .ok_or("hourly data missing or invalid")?;
    let times = hourly
        .get("time")
        .and_then(Value::as_array)
        .ok_or("hourly timestamps missing or invalid")?;
    let values = hourly
        .get(variable)
        .and_then(Value::as_array)
        .ok_or("hourly values missing or invalid")?;
    if times.len() != values.len() {
        return Err("hourly timestamp and value lengths differ");
    }
    Ok((times, values))
}

fn finite_aqi(value: &Value) -> Option<u16> {
    if let Some(integer) = value.as_u64() {
        return u16::try_from(integer).ok();
    }
    let number = value.as_f64()?;
    if !number.is_finite() || number < 0.0 || number > f64::from(u16::MAX) || number.fract() != 0.0
    {
        return None;
    }
    Some(number as u16)
}

fn finite_number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

fn parse_provider_time(value: &str) -> Option<DateTime<Utc>> {
    if let Ok(timestamp) = DateTime::parse_from_rfc3339(value) {
        return Some(timestamp.with_timezone(&Utc));
    }
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M"))
        .ok()
        .map(|timestamp| timestamp.and_utc())
}
