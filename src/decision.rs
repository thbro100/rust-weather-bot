use chrono::{DateTime, Duration, Utc};

use crate::{
    DecisionOutcome, DecisionState, Evaluation, Field, Observation, Recommendation, Thresholds,
};

const CLEAR_CHECKS_REQUIRED: u8 = 2;
const CLEAR_COUNTER_MAX_AGE_SECONDS: i64 = 60 * 60;

/// Apply deterministic recommendation rules without network or filesystem I/O.
pub fn evaluate(
    observation: &Observation,
    thresholds: &Thresholds,
    max_age: Duration,
    previous: &DecisionState,
) -> Evaluation {
    let now = observation.evaluated_at;
    let mut unavailable_fields = Vec::new();

    let temperature_f = current_number(
        &observation.temperature_f,
        "temperature_f",
        now,
        max_age,
        &mut unavailable_fields,
    );
    let precipitation_mm = current_nonnegative(
        &observation.precipitation_mm,
        "precipitation_mm",
        now,
        max_age,
        &mut unavailable_fields,
    );
    let wind_mph = current_nonnegative(
        &observation.wind_mph,
        "wind_mph",
        now,
        max_age,
        &mut unavailable_fields,
    );
    let wind_gust_mph = current_nonnegative(
        &observation.wind_gust_mph,
        "wind_gust_mph",
        now,
        max_age,
        &mut unavailable_fields,
    );
    let precipitation_probability_pct = forecast_probability(
        &observation.precipitation_probability_pct,
        now,
        &mut unavailable_fields,
    );
    let us_aqi = current_aqi(&observation.us_aqi, now, max_age, &mut unavailable_fields);

    let mut close_reasons = Vec::new();

    if let Some(value) = temperature_f {
        if value < thresholds.close_below_temperature_f {
            close_reasons.push(format!(
                "Temperature {value:.1}°F is below {:.1}°F",
                thresholds.close_below_temperature_f
            ));
        } else if value > thresholds.close_above_temperature_f {
            close_reasons.push(format!(
                "Temperature {value:.1}°F is above {:.1}°F",
                thresholds.close_above_temperature_f
            ));
        }
    }
    if let Some(value) = precipitation_mm {
        if value > thresholds.close_precipitation_mm {
            close_reasons.push(format!(
                "Precipitation is {value:.1} mm (close threshold {:.1} mm)",
                thresholds.close_precipitation_mm
            ));
        }
    }
    if let Some(value) = precipitation_probability_pct {
        if value >= thresholds.close_precipitation_probability_pct {
            close_reasons.push(format!(
                "Next-hour precipitation probability is {value:.0}% (threshold {:.0}%)",
                thresholds.close_precipitation_probability_pct
            ));
        }
    }
    if let Some(value) = wind_mph {
        if value >= thresholds.close_wind_mph {
            close_reasons.push(format!(
                "Sustained wind is {value:.1} mph (threshold {:.1} mph)",
                thresholds.close_wind_mph
            ));
        }
    }
    if let Some(value) = wind_gust_mph {
        if value >= thresholds.close_wind_gust_mph {
            close_reasons.push(format!(
                "Wind gusts are {value:.1} mph (threshold {:.1} mph)",
                thresholds.close_wind_gust_mph
            ));
        }
    }
    if let Some(value) = us_aqi {
        if value >= thresholds.close_us_aqi {
            close_reasons.push(format!(
                "US AQI is {value} (close threshold {})",
                thresholds.close_us_aqi
            ));
        }
    }

    let expired_counters = previous
        .counters_updated_at
        .map(|updated_at| {
            updated_at > now
                || now.signed_duration_since(updated_at)
                    > Duration::seconds(CLEAR_COUNTER_MAX_AGE_SECONDS)
        })
        .unwrap_or(true);

    let mut next_state = previous.clone();
    if expired_counters {
        next_state.rain_clear_evaluations = 0;
        next_state.wind_clear_evaluations = 0;
    }

    let rain_is_clear = precipitation_mm
        .is_some_and(|value| value <= thresholds.close_precipitation_mm)
        && precipitation_probability_pct
            .is_some_and(|value| value < thresholds.close_precipitation_probability_pct);
    let wind_is_clear = wind_mph.is_some_and(|value| value < thresholds.close_wind_mph)
        && wind_gust_mph.is_some_and(|value| value < thresholds.close_wind_gust_mph);

    next_state.rain_clear_evaluations =
        update_clear_count(next_state.rain_clear_evaluations, rain_is_clear);
    next_state.wind_clear_evaluations =
        update_clear_count(next_state.wind_clear_evaluations, wind_is_clear);
    next_state.counters_updated_at = Some(now);
    next_state.last_evaluated_at = Some(now);

    let clear_history_ready = next_state.rain_clear_evaluations >= CLEAR_CHECKS_REQUIRED
        && next_state.wind_clear_evaluations >= CLEAR_CHECKS_REQUIRED;
    let outcome = if !close_reasons.is_empty() {
        DecisionOutcome::Close {
            reasons: close_reasons,
        }
    } else if let (
        Some(temperature),
        Some(precipitation),
        Some(wind),
        Some(gust),
        Some(probability),
        Some(aqi),
    ) = (
        temperature_f,
        precipitation_mm,
        wind_mph,
        wind_gust_mph,
        precipitation_probability_pct,
        us_aqi,
    ) {
        if clear_history_ready
            && temperature >= thresholds.open_min_temperature_f
            && temperature <= thresholds.open_max_temperature_f
            && aqi <= thresholds.open_us_aqi
        {
            DecisionOutcome::Open {
                values: vec![
                    format!("Temperature {temperature:.1}?F"),
                    format!("Precipitation {precipitation:.1} mm"),
                    format!("Next-hour precipitation probability {probability:.0}%"),
                    format!("Sustained wind {wind:.1} mph"),
                    format!("Wind gusts {gust:.1} mph"),
                    format!("US AQI {aqi}"),
                ],
            }
        } else {
            DecisionOutcome::Hold
        }
    } else {
        DecisionOutcome::Hold
    };
    match &outcome {
        DecisionOutcome::Close { .. } => next_state.last_determined = Some(Recommendation::Close),
        DecisionOutcome::Open { .. } => next_state.last_determined = Some(Recommendation::Open),
        DecisionOutcome::Hold => {}
    }
    Evaluation {
        outcome,
        unavailable_fields,
        next_state,
    }
}

fn update_clear_count(previous: u8, is_clear: bool) -> u8 {
    if is_clear {
        previous.saturating_add(1)
    } else {
        0
    }
}

fn current_number(
    field: &Field<f64>,
    name: &'static str,
    now: DateTime<Utc>,
    max_age: Duration,
    unavailable: &mut Vec<String>,
) -> Option<f64> {
    let value = match field {
        Field::Available {
            value, observed_at, ..
        } if observed_at <= &now && now.signed_duration_since(*observed_at) <= max_age => *value,
        _ => {
            unavailable.push(name.to_string());
            return None;
        }
    };

    if value.is_finite() {
        Some(value)
    } else {
        unavailable.push(name.to_string());
        None
    }
}

fn current_nonnegative(
    field: &Field<f64>,
    name: &'static str,
    now: DateTime<Utc>,
    max_age: Duration,
    unavailable: &mut Vec<String>,
) -> Option<f64> {
    current_number(field, name, now, max_age, unavailable).and_then(|value| {
        if value >= 0.0 {
            Some(value)
        } else {
            unavailable.push(name.to_string());
            None
        }
    })
}

fn forecast_probability(
    field: &Field<f64>,
    now: DateTime<Utc>,
    unavailable: &mut Vec<String>,
) -> Option<f64> {
    let value = match field {
        Field::Available {
            value,
            observed_at,
            valid_through: Some(valid_through),
        } if observed_at <= &now && *valid_through >= now + Duration::hours(1) => *value,
        _ => {
            unavailable.push("precipitation_probability_pct".to_string());
            return None;
        }
    };

    if value.is_finite() && (0.0..=100.0).contains(&value) {
        Some(value)
    } else {
        unavailable.push("precipitation_probability_pct".to_string());
        None
    }
}

fn current_aqi(
    field: &Field<u16>,
    now: DateTime<Utc>,
    max_age: Duration,
    unavailable: &mut Vec<String>,
) -> Option<u16> {
    match field {
        Field::Available {
            value, observed_at, ..
        } if observed_at <= &now
            && now.signed_duration_since(*observed_at) <= max_age
            && *value <= 500 =>
        {
            Some(*value)
        }
        _ => {
            unavailable.push("us_aqi".to_string());
            None
        }
    }
}
