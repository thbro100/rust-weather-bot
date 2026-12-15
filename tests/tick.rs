mod support;
use chrono::{Duration, TimeZone, Utc};
use window_weather_notifications::{
    decision,
    tick::{plan_tick, PendingNotification},
    DataEpisode, DecisionOutcome, DecisionState, Field, Recommendation,
};

fn at(hour: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 11, hour, 0, 0).unwrap()
}
fn plan(
    previous: &DecisionState,
    obs: &window_weather_notifications::Observation,
) -> window_weather_notifications::tick::TickPlan {
    let config = support::test_config();
    let evaluation = decision::evaluate(obs, &config.thresholds, Duration::hours(1), previous);
    plan_tick(&config, previous, evaluation, obs.evaluated_at)
}
#[test]
fn recovery_discards_a_deferred_outage() {
    let time = at(14);
    let previous = DecisionState {
        data_episode: Some(DataEpisode {
            started_at: time - Duration::hours(1),
            unavailable_fields: vec!["us_aqi".into()],
            notification_sent: false,
        }),
        ..Default::default()
    };
    let result = plan(&previous, &support::clear_observation(time));
    assert!(result.state.data_episode.is_none());
    assert!(result.notifications.is_empty());
}
#[test]
fn hold_does_not_retry_previous_recommendation() {
    let time = at(15);
    let previous = DecisionState {
        last_determined: Some(Recommendation::Close),
        last_successfully_published: Some(Recommendation::Open),
        ..Default::default()
    };
    let mut obs = support::clear_observation(time);
    obs.temperature_f = Field::available(59.0, time);
    let result = plan(&previous, &obs);
    assert!(result.notifications.is_empty());
    assert_eq!(result.state.last_determined, Some(Recommendation::Close));
}
#[test]
fn current_open_replaces_a_deferred_close() {
    let quiet = at(13);
    let mut hot = support::clear_observation(quiet);
    hot.temperature_f = Field::available(80.0, quiet);
    let first = plan(&DecisionState::default(), &hot);
    assert!(first.notifications.is_empty());
    let next = plan(&first.state, &support::clear_observation(at(14)));
    assert_eq!(next.notifications.len(), 1);
    assert!(matches!(
        &next.notifications[0],
        PendingNotification::Recommendation {
            recommendation: Recommendation::Open,
            ..
        }
    ));
}
#[test]
fn partial_outage_and_fresh_close_are_both_planned_in_order() {
    let time = at(15);
    let mut obs = support::clear_observation(time);
    obs.temperature_f = Field::available(80.0, time);
    obs.us_aqi = Field::unavailable("missing");
    let config = support::test_config();
    let evaluation = decision::evaluate(
        &obs,
        &config.thresholds,
        Duration::hours(1),
        &DecisionState::default(),
    );
    assert!(
        matches!(&evaluation.outcome, DecisionOutcome::Close { reasons } if reasons.len() == 1)
    );
    let result = plan_tick(&config, &DecisionState::default(), evaluation, time);
    assert!(matches!(
        &result.notifications[..],
        [
            PendingNotification::DataProblem(_),
            PendingNotification::Recommendation {
                recommendation: Recommendation::Close,
                ..
            }
        ]
    ));
}
