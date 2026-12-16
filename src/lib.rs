pub mod config;
pub mod decision;
pub mod notify;
pub mod runtime;
pub mod scheduling;
pub mod state;
pub mod tick;
pub mod weather;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub use config::{Config, Thresholds};
pub use state::{DataEpisode, DecisionState};

/// A provider value with its UTC reference time and optional forecast coverage.
/// Missing or invalid provider data is represented explicitly, never as zero.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Field<T> {
    Available {
        value: T,
        observed_at: DateTime<Utc>,
        /// Forecast fields use this to state the end of the interval they cover.
        valid_through: Option<DateTime<Utc>>,
    },
    Unavailable {
        reason: String,
    },
}

impl<T> Field<T> {
    pub fn available(value: T, observed_at: DateTime<Utc>) -> Self {
        Self::Available {
            value,
            observed_at,
            valid_through: None,
        }
    }

    pub fn forecast(value: T, observed_at: DateTime<Utc>, valid_through: DateTime<Utc>) -> Self {
        Self::Available {
            value,
            observed_at,
            valid_through: Some(valid_through),
        }
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable {
            reason: reason.into(),
        }
    }
}

/// Normalized weather and air-quality inputs. Units are encoded in field names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub evaluated_at: DateTime<Utc>,
    pub temperature_f: Field<f64>,
    pub precipitation_mm: Field<f64>,
    pub wind_mph: Field<f64>,
    pub wind_gust_mph: Field<f64>,
    pub precipitation_probability_pct: Field<f64>,
    pub us_aqi: Field<u16>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recommendation {
    Open,
    Close,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub title: String,
    pub message: String,
    pub location: String,
    pub evaluated_at: DateTime<Utc>,
    pub recommendation: Option<Recommendation>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DecisionOutcome {
    Hold,
    Close { reasons: Vec<String> },
    Open { values: Vec<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    pub outcome: DecisionOutcome,
    pub unavailable_fields: Vec<String>,
    pub next_state: DecisionState,
}
