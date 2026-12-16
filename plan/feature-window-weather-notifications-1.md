---
goal: Deliver weather-based window recommendations to Android
version: '1.0'
date_created: '2026-12-11'
last_updated: '2026-12-11'
owner: Project owner
status: 'Planned'
tags: [feature, rust, docker, notifications]
---

# Introduction

![Status: Planned](https://img.shields.io/badge/status-Planned-blue)

Build a Rust service that evaluates outdoor conditions for one Coolidge, Arizona home and publishes window recommendations to a self-hosted ntfy server. Deploy both services with Docker Compose, use an existing containerized Caddy reverse proxy for Android access, and provide review checkpoints for an owner learning to direct coding agents. This plan authorizes planning and subsequent implementation assignments; it does not itself deploy the stack or modify the existing Caddy installation.

## 1. Requirements & Constraints

- **REQ-001**: Support one configured location and one Android recipient. Do not require window sensors, indoor sensors, a smart-home system, or a custom Android application. A recommendation does not assert the actual window position.
- **REQ-002**: Poll at startup and every 900 seconds by default. Defaults: latitude `32.977839`, longitude `-111.517624`, display name `Coolidge`, and time zone `America/Phoenix`. Coordinates are approximate and configurable.
- **REQ-003**: Use Open-Meteo's forecast and air-quality APIs, configurable endpoints for tests, Fahrenheit, mph, and US AQI. Retrieve current temperature, precipitation, sustained wind, gusts, hourly precipitation probability, and hourly US AQI. Model forecasts are not measurements at the house. Verify real responses for Coolidge during integration; treat absent or null fields as missing rather than as zero.
- **REQ-004**: Any fresh independent close trigger wins: temperature `< 58Ã‚Â°F` or `> 77Ã‚Â°F`, current precipitation `> 0`, forecast precipitation probability `>= 50%` in the next hour, sustained wind `>= 20 mph`, gusts `>= 30 mph`, or US AQI `>= 101`. Opening requires temperature `>= 60Ã‚Â°F` and `<= 75Ã‚Â°F`, fresh complete required data, no close trigger, AQI `<= 90`, and rain and wind cleared as specified below. All thresholds are configurable.
- **REQ-005**: Rain and wind clear only after two consecutive evaluations, each with all their relevant inputs fresh and below their close thresholds. A failed or missing relevant input resets its counter. On a cold start initialize both counters to zero. Persist counters across ordinary restarts; reset them if their stored observation is over one hour old. A close trigger takes effect without waiting for clearing. Distinct evaluations need not have distinct provider samples.
- **REQ-006**: When neither open nor close is established, retain the last determined open/close state without emitting a new recommendation. This covers temperature and AQI hysteresis bands and first-check uncertainty; an initial indeterminate state emits no recommendation. A stale or missing field never by itself creates a close recommendation.
- **REQ-007**: Send a recommendation only when it differs from the last successfully published recommendation; initial determinate state is eligible. Do not send a new close message merely because its reasons changed. Include location, evaluation time with zone, recommendation, and all fresh active close reasons and values, or the relevant values supporting opening.
- **REQ-008**: Quiet hours default to `[22:00, 07:00)` in the configured IANA time zone, including for data-problem alerts. During quiet hours do not publish; at 07:00 perform a fresh evaluation and send only the latest still-applicable recommendation if it differs from the last successfully published one. Schedule the quiet-hours-end check independently of the normal polling interval.
- **REQ-009**: A required input is usable only when its timestamp is not in the future and is at most 60 minutes old, except forecast values as specified by the provider mapping in TASK-003. Never infer an opening recommendation from missing, null, stale, malformed, or failed data. Fresh independent close triggers still apply during partial outages. Emit one data-problem notification per continuous episode, listing unavailable fields; defer during quiet hours and discard the deferred notification if the episode ends before publication. Recovery has no separate notification; a new or changed recommendation is eligible normally. Persist an episode's sent flag and reset it only on complete recovery.
- **REQ-010**: Persist last determined and successfully published recommendations, clearing counters, and data-outage state in a mounted volume. Retry failed sends on subsequent evaluations using only the latest applicable candidate; update sent state only after an HTTP success. Cancellation of obsolete candidates is required. A timeout after server acceptance can result in a duplicate. Retry a pending data-problem alert alongside, and independently of, any applicable window alert.
- **REQ-011**: Provide a clearly labeled test-notification command that sends through the configured ntfy server without affecting the recommendation or outage state. Log failures and recovery without printing credentials, tokens, or private subscription URLs.
- **REQ-012**: Compose runs the Rust service and self-hosted ntfy on Linux x86-64 with restart policies and persistent volumes. Attach ntfy to a configurable external network shared with the existing Caddy container; no host port is required. Caddy and Cloudflare remain separately managed. Document DNS, Caddy routing, TLS, authenticated phone subscription, and verification on mobile data.
- **SEC-001**: Deny anonymous ntfy read and write access. Provision distinct publisher write-only and subscriber read-only identities for the single topic. Keep passwords and tokens out of version control, command output, logs, and example files; persist the ntfy auth database. Use HTTPS from Android through Caddy. Do not log request authentication headers.
- **SEC-002**: Disable ntfy public signup and unnecessary upstream forwarding; document how to limit externally exposed ntfy service and preserve streaming through Caddy and Cloudflare. Do not claim that published messages have been displayed on the phone.
- **CON-001**: Rust application, containerized deployment, Docker Compose file named `compose.yml`, host Linux x86-64, existing Dockerized Caddy, and existing Cloudflare-managed DNS are fixed requirements.
- **CON-002**: First release is noncommercial personal use with free data sources. ntfy Android uses a persistent connection for self-hosted servers; actual delivery depends on connectivity and Android background settings. Keep ntfy messages cached for 12 hours; old messages may arrive on reconnection.
- **GUD-001**: Keep modules small and deterministic, separate pure decision logic from network and persistence, and provide examples that work without real secrets. Document Rust and agent-workflow choices for the owner.
- **PAT-001**: Separate observation normalization, pure rule evaluation, durable state, scheduling, and publishing. Inject clock and HTTP endpoints for reproducible offline tests.

## 2. Implementation Steps

All paths are relative to repository root. Agents may work in parallel only on the explicitly assigned files after the interface contract in TASK-001 is merged. A task touching another task's files must wait for that task or be integrated by the owner. Each agent reports changed files, commands run, results, and unresolved issues. Do not put real secrets or the user's actual domain in the repository.

### Implementation Phase 1

- **GOAL-001**: Establish a compiling Rust project and a shared contract that unblocks independent agents.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-001 | Owner/integration agent creates `Cargo.toml`, `src/main.rs`, `src/lib.rs`, `.gitignore`, and `docs/interfaces.md`. Specify shared domain types `Observation`, `Field<T>`, `Recommendation`, `DecisionState`, `DataEpisode`, `Config`, and `Notification`, with UTC timestamps; define module entry points `weather::fetch`, `decision::evaluate`, `state::load`/`save`, and `notify::publish`. Use `tokio`, `reqwest` with rustls, `serde`, `serde_json`, `chrono`, `chrono-tz`, `tracing`, and `anyhow` or equivalents. Commit the resulting `Cargo.lock` to make builds reproducible. Add placeholder modules only until assigned agents replace them. Gate: `cargo fmt --check`, `cargo check`, and review of interfaces. | yes | 2026-12-11 |
| TASK-002 | Owner reviews `docs/interfaces.md` against REQ-001 through REQ-012 and approves interfaces before delegation. Assign TASK-003, TASK-004, TASK-005, and TASK-006 to separate small agents; each works only on its allocated files and reports contract mismatches to the owner. | yes | 2026-12-11 |

### Implementation Phase 2

- **GOAL-002**: Implement independently testable data, decision, persistence, and notification components.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-003 | Data agent owns `src/weather.rs` and `tests/weather.rs`. Implement both Open-Meteo clients, request current `temperature_2m,precipitation,wind_speed_10m,wind_gusts_10m`, hourly `precipitation_probability`, and hourly `us_aqi`, specifying `temperature_unit=fahrenheit`, `wind_speed_unit=mph`, `timezone=GMT`, and enough forecast hours to cover now plus one hour. Treat current values as timestamped at API `current.time`; select AQI from the latest hourly timestamp at or before evaluation time. For precipitation probability, take the maximum of hourly buckets whose provider-defined intervals overlap `(now, now + 1 hour]`; validate bucket semantics against the linked provider documentation and encode the mapping in tests. If the required horizon is not fully covered, mark forecast probability unavailable. Use timeouts of 10 seconds and report each missing field independently; do not discard fresh usable fields from the other endpoint. Gate: offline HTTP fixture tests including null values, timestamp boundaries, partial endpoint failure, and all requested units; a separate live smoke check is in TASK-011. | yes | 2026-12-11 |
| TASK-004 | Decision agent owns `src/decision.rs` and `tests/decision.rs`. Implement a pure `evaluate` using REQ-004 through REQ-006 and REQ-009; return current decision, all fresh triggering reasons, missing-field list, and updated clearing counters. Evaluate independent close triggers before complete-data checks. Treat equality at temperature close boundaries as not closing, open boundaries as opening, and AQI 91Ã¢â‚¬â€œ100 as hold. Gate: table-driven threshold, mixed-trigger, missing-input, two-check clearing, startup-gap, counter-expiry, and hysteresis tests. | yes | 2026-12-11 |
| TASK-005 | State agent owns `src/state.rs` and `tests/state.rs`. Implement versioned JSON state in `/data/state.json`, atomic save through a temporary file and rename, initial state when file is absent, and explicit error on corrupt/unsupported state rather than silently resetting. Persist successful publish state, latest evaluation and counter timestamps, and outage episode state. Gate: round-trip, restart, absent file, corrupt file, and failed-write tests. | yes | 2026-12-11 |
| TASK-006 | Notification agent owns `src/notify.rs` and `tests/notify.rs`. Publish HTTPS/HTTP POST to a configurable ntfy base URL and topic using a publisher token from environment, explicit request timeout of 10 seconds, and success only for 2xx responses. Generate text with local timestamp and actionable reasons; implement an explicit test-message function that does not touch state. Gate: mock-server tests for authentication header, body, status errors, timeout, and secret redaction. | yes | 2026-12-11 |

### Implementation Phase 3

- **GOAL-003**: Integrate reliable scheduling, configuration, and end-to-end behavior.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-007 | Integration agent owns `src/config.rs`, `src/main.rs`, `src/lib.rs`, and `tests/integration.rs` after TASK-003 through TASK-006. Implement configuration using documented environment variables in `.env.example`; provide the defaults in REQ-002, REQ-004, REQ-008, and REQ-009. Validate location ranges, nonempty topic and token, threshold ordering, positive interval, and time zone; fail startup with a nonsecret diagnostic on invalid settings. Support `run` and `test-notification` commands, with `run` as default. Drive scheduled evaluation, quiet-hours-end wakeup, latest-only retry, outage episodes, and atomic state updates according to REQ-007 through REQ-011. Use an injected clock and mock HTTP for tests. | yes | 2026-12-11 |
| TASK-008 | Integration agent implements explicit scheduling rules in `src/main.rs`: evaluate immediately on startup; schedule later polls at 900-second intervals from startup by default; also wake at the next quiet-hours end, coalescing simultaneous wakeups. At every wake evaluate first, then update episode and desired recommendation, then publish any currently eligible outage and recommendation messages, and persist after each successful publish. An indeterminate result preserves the prior determined recommendation but cannot cause an open publication while required input is missing. For a failed close or open publish, retry only if that candidate is still the current eligible recommendation; cancel if replaced. Gate: injected-clock tests for quiet-hours transitions, restart, outage recovery, changed pending recommendation, and publishing failure. | yes | 2026-12-11 |
| TASK-009 | Owner reviews phase 2 and phase 3 results with the user: show threshold tests, explain the difference between last determined and last sent state, and demonstrate the simulated quiet-hours and outage scenarios. Resolve contract mismatches and run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`. | yes | 2026-12-11 |

### Implementation Phase 4

- **GOAL-004**: Package, secure, document, and verify the complete stack.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-010 | Deployment agent owns `Dockerfile`, `.dockerignore`, `compose.yml`, `config/ntfy/server.yml`, `.env.example`, and `docs/deployment.md`; coordinate `.env.example` with TASK-007 before merging. Build a multi-stage release image with TLS certificates, a non-root application user, and writable persistent state volume. Use an explicitly versioned ntfy image, ntfy cache and auth volumes, 12-hour cache duration, deny-all anonymous access, disabled signup, and no iOS upstream. Set restart policies and place ntfy on both the application network and external `${CADDY_NETWORK}`; do not publish its port to the host. Document exact ntfy CLI provisioning commands for separate write-only and read-only principals, publisher token creation, secure secret entry, DNS and HTTPS Caddy example, network creation or reuse, Android subscription, battery settings, and rollback. Never embed live credentials in the Compose file. | yes | 2026-12-11 |
| TASK-011 | Integration agent owns `README.md` and `docs/agent-workflow.md`. Document architecture, thresholds, assumptions, configuration, operation, test command, limitation of modeled data and absent sensors, and attribution required by Open-Meteo and its data providers. Provide incremental agent prompts and checkpoints corresponding to the phases, and explain how to inspect diffs and test results. Run `docker compose config` with dummy nonsecret settings and `docker compose build`; use mocked data for automated end-to-end behavior. Perform a separate live read-only Open-Meteo request for Coolidge, verify the requested weather/AQI fields and timestamp mapping, and record the result without requiring a particular current weather value. If live access is unavailable, report it as unverified rather than passing the check. | partial | 2026-12-11 |
| TASK-012 | Owner runs a deployment acceptance exercise on the actual host: create/reuse the external network; configure local secrets and ntfy identities; start the stack; set DNS and Caddy routing; subscribe from Android; send a labeled test alert; verify receipt once on Wi-Fi and once over mobile data; restart both containers and verify authentication and state survive; check logs for secrets. These steps change the owner's infrastructure only when the owner explicitly starts the implementation/deployment work. Record actual outcomes and issues. | | |

## 3. Alternatives

- **ALT-001**: Public ntfy is simpler but the owner explicitly chose self-hosting and authenticated access.
- **ALT-002**: A custom Android application would require a separate mobile project and is unnecessary for the agreed first release.
- **ALT-003**: Indoor and window sensors could improve recommendations but require hardware and integration outside the agreed scope.
- **ALT-004**: Recurring reminders were rejected; notifications occur only on recommendation changes or one per data-outage episode.

## 4. Dependencies

- **DEP-001**: A supported stable Rust toolchain and Cargo, with dependency versions resolved and locked during TASK-001.
- **DEP-002**: Docker Engine and Docker Compose on an always-on Linux x86-64 host, plus an existing Caddy container on an externally managed Docker network.
- **DEP-003**: Open-Meteo forecast and air-quality endpoints, usable noncommercially, with required provider attribution and coverage for the configured coordinates.
- **DEP-004**: A self-hosted ntfy image and Android app, working HTTPS hostname, Cloudflare DNS routing, and network access from the phone.

## 5. Files

- **FILE-001**: `Cargo.toml`, `Cargo.lock`, `src/`, and `tests/` contain the application, locked dependencies, and meaningful offline tests.
- **FILE-002**: `Dockerfile`, `.dockerignore`, and `compose.yml` build and run the application and ntfy.
- **FILE-003**: `config/ntfy/server.yml`, `.env.example`, and `.gitignore` define safe configuration examples and secret exclusions.
- **FILE-004**: `README.md`, `docs/interfaces.md`, `docs/deployment.md`, and `docs/agent-workflow.md` describe contracts, operation, setup, and review checkpoints.

## 6. Testing

- **TEST-001**: Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`; all must pass without external network access or real credentials.
- **TEST-002**: Verify each exact temperature, AQI, wind, gust, and rain boundary; overlapping triggers; both hysteresis bands; two clearing checks; startup uncertainty; and missing or stale inputs.
- **TEST-003**: Verify quiet-hour boundaries including the exact 07:00 wake, changes during quiet hours, state across restart, data outage and recovery, pending-send replacement, and HTTP timeout/retry behavior using a fake clock and mock server.
- **TEST-004**: Validate Compose with dummy configuration, build images, and run an offline integration test of normalized sample data through notification publication; check that anonymous ntfy publish and subscribe are denied.
- **TEST-005**: Perform the distinct live Open-Meteo coverage check and, on the actual host, the separately recorded authenticated Android Wi-Fi and mobile-data delivery checks in TASK-011 and TASK-012.

## 7. Risks & Assumptions

- **RISK-001**: Model output and hourly probability do not guarantee local conditions; no sensor verifies whether windows are open or closed. Include observation time and reasons in alerts.
- **RISK-002**: A network timeout after ntfy acceptance can produce a duplicate on retry; the owner accepted this limitation. Android delivery may be delayed by connectivity or background restrictions.
- **RISK-003**: Strict quiet hours can delay close alerts, including rain, and do not override Android Do Not Disturb. This is the owner's selected behavior.
- **RISK-004**: A phone reconnecting within the 12-hour cache window can receive outdated recommendations followed by newer ones. Alert timestamps make the age visible.
- **RISK-005**: Provider availability, forecast bucket semantics, Cloudflare streaming behavior, and actual ntfy Android reliability require the live checks in TASK-011 and TASK-012. Do not represent unchecked integration as verified.
- **ASSUMPTION-001**: The listed coordinates are an approximate Coolidge city point and can be replaced with more local coordinates by configuration.
- **ASSUMPTION-002**: The application tracks recommendations, not acknowledged user actions; state changes and notification retries use server acceptance, not phone display or window position.
- **ASSUMPTION-003**: The existing Caddy and Cloudflare setup can route the chosen hostname to the external Docker network. The owner controls host setup and credentials.
- **ASSUMPTION-004**: If the initial evaluation has no prior rain/wind clearing history, two successful evaluations are needed before the first open recommendation; a close trigger can still produce an immediate close alert.

## 8. Related Specifications / Further Reading

- [Open-Meteo weather forecast API](https://open-meteo.com/en/docs)
- [Open-Meteo air-quality API and attribution](https://open-meteo.com/en/docs/air-quality-api)
- [ntfy server configuration](https://docs.ntfy.sh/config/)
- [ntfy Android subscription and delivery](https://docs.ntfy.sh/subscribe/phone/)
- [Coolidge geographic coordinates](https://geographic.org/geographic_names/usaname.php?fid=usageo_3&uni=3195)

Phase 4 artifacts are in place. TASK-011 remains partial because Docker/Compose is not installed in the development environment and the read-only Open-Meteo requests could not reach the provider; those checks are unverified. TASK-012 requires acceptance on the owner's Linux host and Android phone.
