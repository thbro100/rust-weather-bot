---
goal: Simplify weather bot boundaries and delivery orchestration while fixing verified failures
version: 1.0
date_created: 2026-12-11
last_updated: 2026-12-11
owner: Todd
status: Planned
tags: [refactor, architecture, reliability, testing]
---

# Introduction

![Status: Planned](https://img.shields.io/badge/status-Planned-blue)

Draft for owner review and approval. The owner selected focused cleanup, preservation of intended behavior with verified bug fixes, Linux container deployment, and Windows development. This document authorizes no implementation or deployment by itself. Existing application and deployment files remain unchanged.

The [2026-12-11 review](../docs/code-quality-review-2026-12-11.md) records findings F-01 through F-07 and their evidence. Baseline: formatting and strict Clippy pass; all 47 existing tests pass on Windows with Rust 1.100.1. Docker builds, Linux execution, live provider coverage, and host/phone acceptance remain unverified. Most implementation files are currently untracked; preserve the owner's working tree and modified original feature plan.

The target flow is: fetch independent provider results concurrently; evaluate pure rules; compute proposed state and current eligible notifications; persist; attempt each message after checking the current clock; checkpoint each successful acknowledgement. Keep JSON state and the current recommendation policy.

## 1. Requirements & Constraints

- **REQ-001**: Preserve the original feature plan's location defaults, environment variable names, thresholds and equality rules, fresh independent close precedence, two clear evaluations, counter expiry, hysteresis, initial uncertainty, and latest-current-candidate retries.
- **REQ-002**: Preserve strict quiet hours for both message categories, one accepted data-problem alert per continuous episode, full-recovery clearing without a recovery message, outage-first attempt order, and independent recommendation attempts after an ordinary outage publish failure. Check quiet eligibility at request start; a request already in flight may complete during quiet hours.
- **REQ-003**: Fix reproduced failures F-03, F-05, F-06, and F-07: invalid default schema, redirect false acceptance, sending after quiet hours begin during a tick, and skipping a morning wake when scheduling begins in daytime with a long poll interval.
- **REQ-004**: Fix F-01's known-storage-failure exposure by saving proposed state before sending and checkpointing after each successful acknowledgement. Stop on persistence errors. Preserve explicit errors on corrupt or unsupported state. Keep version-1 JSON field names, enum encodings, and data types compatible with existing files.
- **REQ-005**: Use a typed decision outcome, named provider results, module-owned configuration/state types, and one delivery executor. Remove duplicated acknowledgement branches, the fourteen-argument validator, the five-field weather tuple, and the redundant final state save.
- **REQ-006**: Support native Windows development and Linux x86-64 container deployment. Retain the `run` default and `test-notification` commands, ten-second HTTP timeouts, and non-root container operation. The test command must never read or write decision state.
- **SEC-001**: Keep tokens, passwords, request authentication headers, and private endpoint URLs out of diagnostics. Preserve deny-all anonymous ntfy access, separate publisher/subscriber identities, disabled signup/upstream forwarding, and existing secret exclusions. Mock tests use loopback addresses and dummy credentials only.
- **CON-001**: Implementation starts only after the owner approves this plan. Do not stage, commit, reset, or overwrite the existing untracked files or original feature-plan edits as part of this draft. Do not change DNS, Caddy, Cloudflare, ntfy accounts, Docker volumes, or Android settings.
- **CON-002**: No database, durable message queue, rule engine, plugin framework, multi-location support, dependency upgrade campaign, or exactly-once delivery claim. HTTP acceptance followed by a failed acknowledgement commit can still duplicate after restart.
- **GUD-001**: Prefer small direct functions and the existing dependencies. Add only two justified runtime seams: persistence fault injection and deterministic sleeping. Keep policy tests behavioral; do not assert private helper call sequences or source layouts.
- **PAT-001**: Pure rule evaluation and tick planning produce data; the runtime owns effect ordering. Production adapters own reusable HTTP clients and parsed transport settings. Preserve per-field provider tolerance instead of rejecting an entire response because one sibling field is malformed.

## 2. Implementation Steps

All paths are repository-relative. All tasks are initially incomplete. Within each phase execute tasks in table order; each task depends on the preceding task in that phase. Each phase depends on completion of the preceding phase. This ordering permits sequential human or agent execution and grants no delegation permission. Run formatting, strict Clippy, and all Rust tests at each phase gate; add targeted tests only for the changed behavior.

### Implementation Phase 1

- **GOAL-001**: Establish reusable behavioral fixtures without changing application behavior. Completion: all existing 47 scenarios still pass and the weather mock correctly captures segmented requests.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-001 | Add `tests/support/mod.rs` with canonical `test_config()`, `clear_observation(at)`, default threshold fixture, and an RAII temporary directory shared by `tests/decision.rs`, `tests/integration.rs`, `tests/weather.rs`, `tests/notify.rs`, and `tests/state.rs`. Preserve explicit per-test overrides and use dummy credentials. Move the duplicated builders rather than adding new production defaults just for tests. Validate constructed test configs once Config::validate exists in TASK-003. | yes | 2026-12-14 |
| TASK-002 | Add `tests/support/http.rs` with bounded loopback request capture that reads through CRLF-CRLF and the complete Content-Length body, scripted status/headers/body responses, configurable delayed responses, and explicit task shutdown/join. Replace the single-read mock in `tests/weather.rs` and the duplicate mock in `tests/notify.rs`. Add a segmented-request fixture test; keep the real ten-second publisher timeout assertion, but abort/join its delayed server immediately after the timeout instead of waiting an extra second. Record baseline commands/results in the review document. | yes | 2026-12-14 |

### Implementation Phase 2

- **GOAL-002**: Put configuration and durable-state invariants in their owning modules. Completion: valid defaults save/load, existing version-1 state round-trips unchanged, and configuration no longer needs the Clippy argument-count exemption.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-003 | Move Config, its redacted Debug implementation, and Thresholds from `src/lib.rs` into `src/config.rs`; retain root-level re-exports. Change `Config::from_lookup` to construct a Config, call `Config::validate(&self)`, then return it. Move threshold checks into `Thresholds::validate(&self)`. Delete the fourteen-argument free validator and its Clippy suppression. Preserve all existing environment names/defaults and validation messages' nonsecret nature. Validate that the bearer value can form a HeaderValue before startup succeeds; do not retain duplicate URL validation paths beyond the parsed client construction in TASK-005. Add a newline-token startup rejection test and have shared fixtures call validate. | yes | 2026-12-14 |
| TASK-004 | Move DecisionState and DataEpisode into `src/state.rs` with root re-exports. Implement Default explicitly using the single STATE_SCHEMA_VERSION constant equal to 1; delete `initial_state()` in favor of Default and delete the schema assignment from `decision::evaluate`. Add tests proving `save(Default::default())` succeeds, a fixed existing version-1 JSON fixture loads and reserializes with unchanged field/enum shape, and unsupported versions/corrupt JSON still fail. Do not silently normalize an explicitly loaded unsupported version. | yes | 2026-12-14 |

### Implementation Phase 3

- **GOAL-003**: Make transport ownership useful and publisher acceptance trustworthy. Completion: redirects cannot advance sent state, provider requests start independently, and partial failures retain usable fields.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-005 | Replace per-call notification client creation in `src/notify.rs` with `NtfyClient::new(&Config) -> Result<Self>`, `publish(&Notification)`, and a labeled `publish_test(location)` method. Store one ten-second-timeout reqwest Client, parsed topic URL, sensitive bearer HeaderValue, and configured time zone. Set `reqwest::redirect::Policy::none()`. Treat only the configured request's 2xx response as accepted and keep all errors sanitized. Update `src/main.rs` test-notification dispatch and `tests/notify.rs`. Add loopback tests for 301/302/303/307/308 responses, no follow-up request to Location, 401/403/500 failure, existing 2xx success, and error redaction. Remove superseded stateless functions once callers migrate. | yes | 2026-12-14 |
| TASK-006 | In `src/weather.rs`, introduce `WeatherClient::new(&Config) -> Result<Self>` owning one ten-second-timeout Client, parsed provider URLs, and coordinates; implement `fetch(evaluated_at)`. Join weather and AQI request futures with `tokio::join!`, preserving both Results independently. Replace NormalizedWeather's positional tuple with a private named struct and one explicit unavailable constructor. Add a private `hourly_series(payload, variable)` helper returning aligned borrowed timestamp/value arrays after object/array/length validation; retain explicit probability coverage and AQI selection algorithms. Do not add strict whole-response deserialization. Update tests for one-endpoint failure in both directions, malformed sibling fields, malformed JSON, mismatched series, probability gaps, and existing boundary mapping. Verify concurrent initiation by withholding both mock responses until both requests have arrived, with a bounded timeout; avoid wall-clock performance assertions. | yes | 2026-12-14 |
| TASK-007 | Change `src/runtime.rs` HttpServices to own WeatherClient and NtfyClient and construct it once in `run`. Remove Config arguments from RuntimeServices::fetch/publish because production clients already own transport settings. Update FakeServices and all call sites. Remove async_trait annotations from synchronous Clock/implementations. Keep async_trait for async service/storage seams. Confirm no `Client::builder` remains inside per-tick fetch or publish methods. | yes | 2026-12-14 |

### Implementation Phase 4

- **GOAL-004**: Separate policy from effects and centralize reliable delivery. Completion: pure policy tests cover candidate selection; fault tests prove checkpoint ordering; quiet-hour transitions stop new requests.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-008 | In `src/lib.rs` replace Evaluation's independent determined/close_reasons/opening_values fields with `DecisionOutcome::{Hold, Close { reasons: Vec<String> }, Open { values: Vec<String> }}` and Evaluation `{ outcome, unavailable_fields, next_state }`. Change `src/decision.rs::evaluate` to take Observation, Thresholds, maximum age as chrono::Duration, and previous state rather than full Config. Preserve all threshold comparisons and counter semantics. Destructure six usable options together before constructing opening values; remove the all_required_fresh/unwrap coupling. Update existing decision/runtime tests using exhaustive outcome matches; preserve six required fields and their stable unavailable names. | yes | 2026-12-14 |
| TASK-009 | Add `src/tick.rs` with pure `plan_tick(config, previous, evaluation, evaluated_at) -> TickPlan`, TickPlan `{ state, notifications }`, and `PendingNotification::{DataProblem(Notification), Recommendation { recommendation, notification }}`. Plan outage start/continuation/recovery, quiet suppression at evaluation time, changed-current-recommendation eligibility, and outage-first ordering here. Give PendingNotification one `acknowledge(&self, &mut DecisionState)` match. Build message titles/body text here with the same location/evaluation-time/reasons content. Keep Notification's existing transport shape for test notifications; do not serialize TickPlan or persist pending message bodies. Update `src/lib.rs` exports. Add pure tests for recovered deferred episodes, indeterminate suppression, obsolete candidate replacement, and mixed partial-outage close. | yes | 2026-12-14 |
| TASK-010 | In `src/state.rs` add the narrow async StateStore load/save trait and FileStateStore holding a PathBuf, delegating to the existing atomic JSON implementation. Inject the store into `src/runtime.rs::evaluate_tick`; construct it once in `run`. Execute TickPlan with one loop: save proposed state; for each planned notification, re-read Clock and skip new requests if quiet hours now apply; on publish success acknowledge and immediately save; on publish failure leave acknowledgement pending and continue to the other message; on any save error return before further publishes. Return current state without an extra final save. Preserve evaluation time even when the eligibility clock advances. Keep storage fatal errors explicit and retain atomic temp-file cleanup. | yes | 2026-12-14 |
| TASK-011 | Extend `tests/integration.rs` with a counting/failing StateStore fake and advancing Clock. Test initial save failure causes zero sends; first acknowledgement-save failure prevents the second send; a failed outage publish still allows current Close; success is suppressed after reload; 21:59:59 fetch completion at 22:00:01 sends nothing; and the first message advancing time across 22:00 suppresses the second. Also connect a scripted redirecting NtfyClient through the services seam and assert sent state never advances. Cover recovery and latest-only retry after a quiet deferral. Record the remaining publish/acknowledgement crash window explicitly rather than asserting impossible exactly-once behavior. | yes | 2026-12-14 |

### Implementation Phase 5

- **GOAL-005**: Guarantee a future morning wake independent of polling and test real loop orchestration. Completion: daytime and quiet-hour scheduling both select 07:00 when it precedes polling; slow ticks skip missed slots.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-012 | Move calendar/cadence functions from `src/runtime.rs` to `src/scheduling.rs`; keep them directly callable for tests. Replace conditional quiet_hours_end_after with `next_quiet_end_after(now, timezone, end_hour) -> Result<DateTime<Utc>>`, always strictly after now regardless of current quiet status. For an ambiguous local end hour choose the earliest occurrence strictly after now; for a nonexistent hour move forward minute-by-minute for at most 180 minutes to the first valid local time, then return an explicit error if unresolved. Delete local.and_utc fallback. Make next_wake_at the minimum of next poll and future quiet end. Preserve is_quiet_at's local-hour interval semantics and exact-end exclusion. Add December 11 21:00 Phoenix / December 12 09:00 next-poll regression expecting December 12 07:00, daytime quiet ranges, midnight, simultaneous wake, and America/New_York spring-gap/fall-ambiguity tests. | yes | 2026-12-14 |
| TASK-013 | Refactor `src/runtime.rs::run` around a testable `run_loop` with injected Clock, RuntimeServices, StateStore, and an async Sleeper::sleep_until boundary; retain a Tokio-backed production sleeper. Production setup loads state and constructs adapters once. Evaluate immediately, then recompute the next startup-anchored poll using clock.now() after each tick completes, skipping elapsed poll slots, and combine it with next_quiet_end_after. Propagate scheduling errors. Add loop tests with a fake sleeper that records/advances time and returns a sentinel error after a bounded number of wakes; prove coincident wakes produce one evaluation, an eleven-second tick on a five-second interval next polls at second fifteen, and a long daytime interval still wakes at the morning boundary. | yes | 2026-12-14 |

### Implementation Phase 6

- **GOAL-006**: Verify the integrated behavior and make operation match the implementation. Completion: local Rust checks pass, platform/container evidence is recorded accurately, and documentation describes current boundaries and guarantees.

| Task | Description | Completed | Date |
|------|-------------|-----------|------|
| TASK-014 | Add one offline lifecycle scenario in `tests/integration.rs` using real WeatherClient and NtfyClient against scripted loopback providers/publisher, a temporary FileStateStore, and fake clock. Feed a clear observation twice to establish Open, a partial AQI outage plus fresh hot temperature to establish Close, restart by loading the state, and recover with the same current Close. Assert the accepted sequence is Open, one data-problem alert, Close; restart/recovery add no duplicate alert. Inspect authenticated request shape using dummy credentials and confirm successful-send/episode fields in persisted JSON. Keep production endpoints unused. | yes | 2026-12-14 |
| TASK-015 | Update `docs/interfaces.md`, `README.md`, `docs/agent-workflow.md`, and `docs/deployment.md` for module ownership, constructors, typed outcome, tick plan, failure protocol, and current verification. Remove obsolete claims that Phase 3 runtime remains unimplemented. Explain that copying .env does not load it into a native process; show explicit nonsecret PowerShell environment setup and require the token in the process environment, with no token echoed or copied into source. Preserve Compose's existing .env interpolation behavior and separate test-notification from stateful runtime. Keep the original feature plan unchanged. | yes | 2026-12-14 |
| TASK-016 | Run `cargo fmt --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, and `cargo test --locked --offline` on Windows and on Linux x86-64, using Rust 1.100.1 with dependencies pre-cached. Record actual command results and platform details in `docs/code-quality-review-2026-12-11.md`; missing platform access is an explicit unverified gate. Review version-1 state compatibility, public root re-exports, no real credentials, no file over 1,000 lines, and removal of the duplicated protocol/validator/tuple. No new test-count target substitutes for behavioral coverage. | no | |
| TASK-017 | On an available Docker host, validate `compose.yml` using the safe example settings file (`--env-file .env.example`) and explicit dummy publisher/topic/public URL/network environment values; use `docker compose --env-file .env.example config --quiet` so no real token is printed. Run `docker compose --env-file .env.example build app`. Do not start services or touch external networks/volumes. Verify the existing Dockerfile build still works with changed source modules and locked dependencies. Record pass/failure/unavailable in `docs/deployment.md` and the review. Leave actual DNS, ntfy ACL, live provider, and Android acceptance tasks from the original plan open. | no | |

## 3. Alternatives

- **ALT-001**: Merely split evaluate_tick into several helpers while retaining duplicated publish/checkpoint branches. Rejected because it relocates the protocol instead of making it explicit and testable.
- **ALT-002**: Add SQLite or a durable outbox to pursue exactly-once publication. Rejected for this single-instance personal service; local transactions cannot make the remote HTTP acceptance atomic and a persisted stale message queue conflicts with latest-current-candidate evaluation.
- **ALT-003**: Strictly deserialize each complete provider response into serde DTOs. Rejected because one malformed sibling field could discard independent usable data. Use named normalized results and a small series reader instead.
- **ALT-004**: Introduce a generic configurable weather-rule engine or a separate type for every scalar setting. Rejected because the fixed six-input policy is clearer as explicit typed Rust functions.
- **ALT-005**: Add CI provisioning, toolchain/dependency upgrades, generalized retry/backoff, graceful shutdown, multi-instance locking, or deployment health checks during this cleanup. Deferred because they are separate operational changes; run the required platform/container checks and resolve failures before widening scope.

## 4. Dependencies

- **DEP-001**: Owner approval of this draft is required before TASK-001. The scope preferences are already answered and need no further confirmation.
- **DEP-002**: Installed Rust 1.100.1, rustfmt, Clippy, and cached Cargo.lock dependencies for offline checks. On the current Windows shell invoke `C:\Users\todd\.cargo\bin\cargo.exe` explicitly because its directory is not on PATH.
- **DEP-003**: Current tokio, reqwest, async-trait, chrono, chrono-tz, serde, serde_json, tracing, and anyhow dependencies are sufficient; no new production crate is planned. Existing atomic file replacement must continue working on Windows and Linux.
- **DEP-004**: A Linux x86-64 runner and a Docker/Compose host are required to complete TASK-016 and TASK-017. Their absence blocks those validation gates, not earlier local implementation; report the limitation instead of marking the phase complete.

## 5. Files

- **FILE-001**: `src/lib.rs`, `src/config.rs`, `src/state.rs` own/re-export types, validate configuration, implement valid initial state, and expose the storage seam.
- **FILE-002**: `src/decision.rs`, new `src/tick.rs`, `src/runtime.rs`, and new `src/scheduling.rs` implement pure decisions, tick planning, effect execution, and scheduling.
- **FILE-003**: `src/weather.rs`, `src/notify.rs`, and `src/main.rs` own reusable clients and command dispatch.
- **FILE-004**: New `tests/support/mod.rs`, new `tests/support/http.rs`, and all five existing test suites contain consolidated fixtures and behavioral regressions; scheduling tests may live inside `src/scheduling.rs`.
- **FILE-005**: `docs/interfaces.md`, `README.md`, `docs/agent-workflow.md`, `docs/deployment.md`, and `docs/code-quality-review-2026-12-11.md` describe final contracts and observed validation. `compose.yml`, Dockerfile, and ntfy configuration are validation inputs; no edits are planned unless a reproduced validation failure requires a separately described correction.

## 6. Testing

- **TEST-001**: Preserve every existing threshold, outage, quiet-hour, restart, atomic-replace, timeout, and redaction scenario from the 47-test baseline; shared fixtures must not weaken their assertions.
- **TEST-002**: Default state saves and reloads with schema 1; a fixed pre-cleanup version-1 JSON fixture retains its field and enum shape. Unsupported/corrupt files still fail explicitly.
- **TEST-003**: Publisher 3xx never follows Location and never acknowledges; 2xx acknowledges; 401/403/500/timeouts remain pending with sanitized diagnostics.
- **TEST-004**: Provider requests both start before either must finish; either endpoint can fail independently; malformed siblings retain usable fields; AQI latest-at-or-before and full maximum-overlapping probability coverage remain unchanged.
- **TEST-005**: Pure tick planning preserves Hold, latest-only retry, outage continuity, recovery cancellation, changed-reason suppression, and fresh Close during partial failure. Executor tests prove zero sends after an initial persistence failure and no subsequent send after failed acknowledgement persistence.
- **TEST-006**: Quiet checks use current pre-request time for each message, including fetch and previous-message crossings. Long daytime polls still wake at 07:00; exact boundaries, daylight-saving resolution, coalesced wakes, and post-completion cadence are exercised through the scheduler and loop seams.
- **TEST-007**: The offline HTTP lifecycle passes through normalization, decision, planning, publication, real JSON persistence, restart, and recovery using dummy credentials. Test-notification remains labeled and has no state I/O.
- **TEST-008**: Windows/Linux formatting, strict Clippy, tests, Compose validation, and container build have recorded outcomes. Live provider/host/phone checks are listed separately and never inferred from mock or build success.

## 7. Risks & Assumptions

- **RISK-001**: Changing internal interfaces touches several suites at once. Preserve root type re-exports and use the ordered phases; avoid compatibility wrappers that retain obsolete stateless client creation solely for old tests.
- **RISK-002**: Persist-before-send prevents publication when that checkpoint is already failing, but a later failure after remote acceptance remains ambiguous. Fatal storage errors stop the tick; restart may duplicate the accepted message. The plan provides no exactly-once guarantee.
- **RISK-003**: Aggressive parser cleanup can accidentally turn per-field failures into full-endpoint failures or change hourly interval semantics. Keep fixtures for malformed siblings and horizon boundaries before removing duplicated parsing code.
- **RISK-004**: Daylight-saving gaps/ambiguities require an explicit convention. This plan uses the next valid local minute for gaps and earliest still-future occurrence for ambiguity; a gap beyond the bounded search is an error, never implicit UTC.
- **RISK-005**: Re-reading quiet eligibility cannot retract an already started HTTP request. Tests and docs define strict suppression as starting no new publish request during quiet hours.
- **ASSUMPTION-001**: One app instance owns the JSON state file. Multi-process coordination and distributed deduplication remain outside this cleanup.
- **ASSUMPTION-002**: Existing thresholds, one-location scope, one Android recipient, twelve-hour ntfy cache, and private authenticated deployment remain the intended product behavior.
- **ASSUMPTION-003**: The owner wants a reviewable draft now. This plan records answered scope questions; approval to implement is still pending and no other product decision is required to begin the proposed phases.

## 8. Related Specifications / Further Reading

- [Review evidence and critique](../docs/code-quality-review-2026-12-11.md)
- [Original feature requirements and unfinished acceptance work](feature-window-weather-notifications-1.md)
- [Current shared interfaces](../docs/interfaces.md)
- [Current deployment guide](../docs/deployment.md)
- [reqwest 0.12.28 redirect policy](https://docs.rs/reqwest/0.12.28/reqwest/struct.ClientBuilder.html#method.redirect)
- [Open-Meteo forecast variable interval definitions](https://open-meteo.com/en/docs)
