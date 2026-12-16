mod support;
use chrono::{Duration, TimeZone, Utc};
use support::{clear_observation as observation, test_config as config};
use window_weather_notifications::{
    decision, DataEpisode, DecisionOutcome, DecisionState, Field, Observation, Recommendation,
};

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap()
}

fn evaluate(
    obs: &Observation,
    previous: &DecisionState,
) -> window_weather_notifications::Evaluation {
    decision::evaluate(obs, &config().thresholds, Duration::seconds(3600), previous)
}

fn recommendation(outcome: &DecisionOutcome) -> Option<Recommendation> {
    match outcome {
        DecisionOutcome::Hold => None,
        DecisionOutcome::Close { .. } => Some(Recommendation::Close),
        DecisionOutcome::Open { .. } => Some(Recommendation::Open),
    }
}

#[test]
fn temperature_close_boundaries_are_strict() {
    let mut obs = observation(now());
    obs.temperature_f = Field::available(57.9, now());
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        Some(Recommendation::Close)
    );

    obs.temperature_f = Field::available(58.0, now());
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        None
    );
    obs.temperature_f = Field::available(77.0, now());
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        None
    );
    obs.temperature_f = Field::available(77.1, now());
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        Some(Recommendation::Close)
    );
}

#[test]
fn each_non_temperature_close_boundary_is_inclusive_as_specified() {
    let base = observation(now());

    let mut obs = base.clone();
    obs.precipitation_mm = Field::available(0.01, now());
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        Some(Recommendation::Close)
    );

    let mut obs = base.clone();
    obs.precipitation_probability_pct = Field::forecast(50.0, now(), now() + Duration::hours(1));
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        Some(Recommendation::Close)
    );

    let mut obs = base.clone();
    obs.wind_mph = Field::available(20.0, now());
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        Some(Recommendation::Close)
    );

    let mut obs = base.clone();
    obs.wind_gust_mph = Field::available(30.0, now());
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        Some(Recommendation::Close)
    );

    let mut obs = base;
    obs.us_aqi = Field::available(101, now());
    assert_eq!(
        recommendation(&evaluate(&obs, &DecisionState::default()).outcome),
        Some(Recommendation::Close)
    );
}

#[test]
fn mixed_close_triggers_are_all_reported_during_partial_failure() {
    let mut obs = observation(now());
    obs.temperature_f = Field::available(55.0, now());
    obs.wind_mph = Field::available(25.0, now());
    obs.us_aqi = Field::unavailable("air provider failed");

    let result = evaluate(&obs, &DecisionState::default());
    assert_eq!(recommendation(&result.outcome), Some(Recommendation::Close));
    match &result.outcome {
        DecisionOutcome::Close { reasons } => assert_eq!(reasons.len(), 2),
        other => panic!("unexpected outcome: {other:?}"),
    }
    assert_eq!(result.unavailable_fields, vec!["us_aqi"]);
}

#[test]
fn stale_and_future_inputs_are_unavailable_and_do_not_create_close_by_themselves() {
    let at = now();
    let mut obs = observation(at);
    obs.temperature_f = Field::available(40.0, at - Duration::minutes(61));
    obs.wind_gust_mph = Field::available(80.0, at + Duration::seconds(1));

    let result = evaluate(&obs, &DecisionState::default());
    assert_eq!(recommendation(&result.outcome), None);
    assert!(result
        .unavailable_fields
        .contains(&"temperature_f".to_string()));
    assert!(result
        .unavailable_fields
        .contains(&"wind_gust_mph".to_string()));
    assert!(matches!(result.outcome, DecisionOutcome::Hold));
}

#[test]
fn fresh_close_trigger_still_wins_when_other_required_data_is_missing() {
    let mut obs = observation(now());
    obs.wind_mph = Field::available(20.0, now());
    obs.us_aqi = Field::unavailable("missing");
    obs.precipitation_mm = Field::unavailable("missing");

    let result = evaluate(&obs, &DecisionState::default());
    assert_eq!(recommendation(&result.outcome), Some(Recommendation::Close));
    assert!(result.unavailable_fields.contains(&"us_aqi".to_string()));
    assert!(result
        .unavailable_fields
        .contains(&"precipitation_mm".to_string()));
}

#[test]
fn rain_and_wind_need_two_consecutive_clear_evaluations_to_open() {
    let first = evaluate(&observation(now()), &DecisionState::default());
    assert_eq!(recommendation(&first.outcome), None);
    assert_eq!(first.next_state.rain_clear_evaluations, 1);
    assert_eq!(first.next_state.wind_clear_evaluations, 1);

    let second = evaluate(
        &observation(now() + Duration::minutes(15)),
        &first.next_state,
    );
    assert_eq!(recommendation(&second.outcome), Some(Recommendation::Open));
    assert_eq!(second.next_state.rain_clear_evaluations, 2);
    assert_eq!(second.next_state.wind_clear_evaluations, 2);
    assert_eq!(
        second.next_state.last_determined,
        Some(Recommendation::Open)
    );
}

#[test]
fn a_missing_relevant_input_resets_only_its_clear_counter() {
    let at = now();
    let previous = DecisionState {
        rain_clear_evaluations: 1,
        wind_clear_evaluations: 1,
        counters_updated_at: Some(at),
        ..DecisionState::default()
    };
    let mut obs = observation(at + Duration::minutes(15));
    obs.precipitation_probability_pct = Field::unavailable("missing");

    let result = evaluate(&obs, &previous);
    assert_eq!(result.next_state.rain_clear_evaluations, 0);
    assert_eq!(result.next_state.wind_clear_evaluations, 2);
    assert_eq!(recommendation(&result.outcome), None);
}

#[test]
fn an_uncleared_rain_or_wind_value_resets_the_relevant_counter() {
    let at = now();
    let previous = DecisionState {
        rain_clear_evaluations: 1,
        wind_clear_evaluations: 1,
        counters_updated_at: Some(at),
        ..DecisionState::default()
    };
    let mut obs = observation(at + Duration::minutes(15));
    obs.precipitation_probability_pct = Field::forecast(
        50.0,
        obs.evaluated_at,
        obs.evaluated_at + Duration::hours(1),
    );
    obs.wind_mph = Field::available(20.0, obs.evaluated_at);

    let result = evaluate(&obs, &previous);
    assert_eq!(recommendation(&result.outcome), Some(Recommendation::Close));
    assert_eq!(result.next_state.rain_clear_evaluations, 0);
    assert_eq!(result.next_state.wind_clear_evaluations, 0);
}

#[test]
fn expired_counter_history_resets_before_counting_current_clear_check() {
    let at = now();
    let previous = DecisionState {
        rain_clear_evaluations: 2,
        wind_clear_evaluations: 2,
        counters_updated_at: Some(at - Duration::hours(1) - Duration::seconds(1)),
        last_determined: Some(Recommendation::Close),
        ..DecisionState::default()
    };
    let result = evaluate(&observation(at), &previous);
    assert_eq!(recommendation(&result.outcome), None);
    assert_eq!(result.next_state.rain_clear_evaluations, 1);
    assert_eq!(result.next_state.wind_clear_evaluations, 1);
    assert_eq!(
        result.next_state.last_determined,
        Some(Recommendation::Close)
    );
}

#[test]
fn exact_one_hour_counter_age_remains_valid() {
    let at = now();
    let previous = DecisionState {
        rain_clear_evaluations: 1,
        wind_clear_evaluations: 1,
        counters_updated_at: Some(at - Duration::hours(1)),
        ..DecisionState::default()
    };
    let result = evaluate(&observation(at), &previous);
    assert_eq!(recommendation(&result.outcome), Some(Recommendation::Open));
}

#[test]
fn temperature_and_aqi_hysteresis_hold_the_previous_determination() {
    let at = now();
    let previous = DecisionState {
        last_determined: Some(Recommendation::Open),
        rain_clear_evaluations: 2,
        wind_clear_evaluations: 2,
        counters_updated_at: Some(at),
        data_episode: Some(DataEpisode {
            started_at: at,
            unavailable_fields: vec![],
            notification_sent: false,
        }),
        ..DecisionState::default()
    };
    let mut obs = observation(at + Duration::minutes(15));
    obs.temperature_f = Field::available(59.0, obs.evaluated_at);
    obs.us_aqi = Field::available(95, obs.evaluated_at);

    let result = evaluate(&obs, &previous);
    assert_eq!(recommendation(&result.outcome), None);
    assert_eq!(
        result.next_state.last_determined,
        Some(Recommendation::Open)
    );
    assert_eq!(result.next_state.data_episode, previous.data_episode);
}

#[test]
fn open_temperature_boundaries_and_aqi_90_are_inclusive_but_91_to_100_holds() {
    let at = now();
    let ready_state = DecisionState {
        rain_clear_evaluations: 2,
        wind_clear_evaluations: 2,
        counters_updated_at: Some(at),
        ..DecisionState::default()
    };

    for temperature in [60.0, 75.0] {
        let mut obs = observation(at + Duration::minutes(15));
        obs.temperature_f = Field::available(temperature, obs.evaluated_at);
        obs.us_aqi = Field::available(90, obs.evaluated_at);
        assert_eq!(
            recommendation(&evaluate(&obs, &ready_state).outcome),
            Some(Recommendation::Open),
            "temperature {temperature}°F should be an inclusive open boundary"
        );
    }

    for aqi in [91, 100] {
        let mut obs = observation(at + Duration::minutes(15));
        obs.us_aqi = Field::available(aqi, obs.evaluated_at);
        assert_eq!(
            recommendation(&evaluate(&obs, &ready_state).outcome),
            None,
            "AQI {aqi} should hold in the 91–100 hysteresis band"
        );
    }
}

#[test]
fn initial_indeterminate_observation_emits_no_determination() {
    let mut obs = observation(now());
    obs.temperature_f = Field::unavailable("no current temperature");
    let result = evaluate(&obs, &DecisionState::default());
    assert_eq!(recommendation(&result.outcome), None);
    assert_eq!(result.next_state.last_determined, None);
}
