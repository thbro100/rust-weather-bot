# Shared application interfaces

The runtime fetches providers concurrently, evaluates deterministic rules, plans
the current eligible notifications, saves proposed state, and then publishes
and checkpoints each accepted notification. The following interfaces describe
the current implementation.

## Ownership and domain types

- `src/config.rs` owns `Config` and `Thresholds`, including validation and
  redacted configuration diagnostics. Both are re-exported at the crate root.
- `src/state.rs` owns `DecisionState`, `DataEpisode`, version-1 JSON
  validation, and atomic file persistence. The types are re-exported at the
  crate root. Corrupt or unsupported state fails explicitly.
- `src/lib.rs` owns `Field<T>`, `Observation`, `Recommendation`,
  `Notification`, and `Evaluation`. Fields retain timestamps and represent
  missing data explicitly. An evaluation carries a `DecisionOutcome` of
  `Hold`, `Close { reasons }`, or `Open { values }`, unavailable field
  names, and proposed state.
- `src/tick.rs` owns pure `plan_tick`, `TickPlan`, and
  `PendingNotification`. The plan holds current candidates, not a durable
  queue; a pending notification updates acknowledgement state only on success.
- `src/scheduling.rs` owns quiet-hour and anchored polling calculations.
  Quiet-end wakes are independent of polling, including with long daytime
  intervals. Daylight-saving gaps move to the first valid local minute and
  repeated times use the earliest still-future occurrence.

## Module entry points

```rust,ignore
let store = FileStateStore::new(&config.state_path);
let previous = store.load().await?;
let weather = WeatherClient::new(&config)?;
let observation = weather.fetch(evaluated_at).await?;
let evaluation = decision::evaluate(&observation, &config.thresholds, max_age, &previous);
let plan = tick::plan_tick(&config, &previous, evaluation, evaluated_at);
store.save(&plan.state).await?;
let publisher = NtfyClient::new(&config)?;
publisher.publish(&notification).await?;
publisher.publish_test(&config.location_name).await?;
```

Production constructs clients and store once. Each HTTP client uses a ten-second
timeout; provider results and fields remain independent. The publisher does not
follow redirects and accepts only 2xx from the configured request.

The runtime saves the plan before any publication, checks the current clock
before starting each request, and immediately saves each successful
acknowledgement. A storage error stops the tick; an ordinary publish failure
leaves its acknowledgement pending and does not prevent another eligible
message. Requests already in flight can finish during quiet hours. Acceptance
and its local acknowledgement are not atomic: a crash or save failure after
acceptance can cause a duplicate after restart.

`test-notification` sends a labeled connectivity message without reading or
writing decision state. Tokens and private endpoint URLs must not appear in
diagnostics. Configuration names and defaults are in `.env.example`.

## Cross-module behavior required by the plan

- Weather uses Open-Meteo forecast and air-quality APIs, with °F, mph, GMT,
  and US AQI. Current fields use the provider's current timestamp. AQI is the
  latest hourly value at or before evaluation. Open-Meteo defines
  `precipitation_probability` at timestamp `t` for the preceding hour,
  `(t - 1 hour, t]`. Next-hour probability is the maximum across buckets
  overlapping `(evaluation, evaluation + 1 hour]`; incomplete coverage is
  unavailable.
- Current data is fresh only if its timestamp is not future-dated and is at
  most 60 minutes old (configurable for reproducible testing). Forecast
  probability must cover the entire requested horizon. Each field is checked
  independently.
- Close triggers are temperature `< 58°F` or `> 77°F`, precipitation `> 0`,
  next-hour precipitation probability `>= 50%`, sustained wind `>= 20 mph`,
  gusts `>= 30 mph`, or US AQI `>= 101`. Any fresh independent close trigger
  wins during partial data failure. Opening requires complete fresh data,
  temperature 60–75°F inclusive, AQI `<= 90`, no close trigger, and two
  consecutive clear evaluations for rain and wind. All thresholds are
  configurable through `Thresholds`.
- A relevant missing/stale rain or wind input resets that category's clear
  counter. A cold start begins both counters at zero. Persisted counters older
  than one hour reset. An indeterminate evaluation holds the last determined
  state; the initial indeterminate state produces no recommendation.
- Only a recommendation different from the last successfully published one is
  eligible. Changing close reasons alone does not create another close alert.
  A failed publication does not advance the successfully-published state.
- Quiet hours default to 22:00–07:00 in the configured IANA zone. The runtime
  wakes at quiet-hours end independently of polling and evaluates fresh data
  before considering deferred messages. A data episode produces at most one
  alert, pending until quiet hours end; full recovery clears it without a
  recovery alert.
- Store state in `/data/state.json` in the deployment. Missing state means
  initial state; corrupt or unsupported state is an explicit error, never a
  silent reset. Save proposed state before sending, then checkpoint after each successful
  publish. Preserve only the latest applicable recommendation for retries.

