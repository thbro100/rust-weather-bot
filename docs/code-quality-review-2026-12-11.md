# Code quality review: 2026-12-11

Scope: the entire working tree, including application, tests, deployment files, and documentation. The repository has one commit containing the original feature plan; most implementation files are untracked. This is a codebase audit, not a claim about regressions introduced by a particular commit. No application, test, deployment, or existing plan files were changed during this review.

The thermo-nuclear code quality review standard was applied. The owner selected focused structural cleanup, preservation of intended behavior with verified bug fixes, Linux deployment, and Windows development. Implementation remains pending approval of [the cleanup plan](../plan/refactor-weather-bot-cleanup-1.md).

## Assessment

The basic module split is sensible, and the existing tests establish useful threshold, outage, and retry behavior. However, several interfaces encode relationships through conventions rather than their types, and the runtime mixes policy with effects. I would require the changes below before treating this implementation as a reliable foundation for more features.

The main simplification is to compute a tick's proposed state and eligible messages as data, then execute one publishing/checkpoint loop. This deletes the two separate acknowledgement paths and makes disk and timing failures testable. Keep JSON persistence, the current provider model, and the existing threshold policy; a framework or database rewrite is unwarranted.

File size is not the problem. Application files are 30–346 lines; the largest test file is 454 lines. None approaches the skill's 1,000-line threshold. Decompose by responsibility rather than by an arbitrary size target.

Priorities: P1 = externally visible correctness issue to fix before deployment; P2 = structural issue or narrower correctness gap to fix during cleanup. Findings are ordered with structural simplification first, followed by verified behavioral failures.

## Findings

### F-01 / P2: The runtime hides the persistence protocol inside duplicated delivery branches

Evidence: `src/runtime.rs:52–167`, particularly the publishing/checkpoint branches at lines 124–130 and 156–158, followed by the unconditional save at line 167.

`evaluate_tick` fetches, evaluates rules, creates/recovers outage episodes, decides quiet-hour eligibility, formats both message categories, publishes, acknowledges, and writes state. Weather and publication are injectable, but persistence is hard-coded. The two message paths implement the same protocol separately, and a tick with two successful messages writes state three times, including a redundant final checkpoint.

The consequence is more than readability. A local probe set the state destination to a directory. The tick published once and then failed to save. In a restart loop, an unchanged accepted recommendation can be published again because its acknowledgement never became durable. This disk failure is distinct from the already documented network timeout ambiguity.

Remedy: introduce a pure `plan_tick` returning proposed state and an ordered list of typed pending notifications. Inject a small state-store boundary into the executor. Persist evaluated state before sending; after each accepted message, apply its typed acknowledgement and persist immediately. If a checkpoint fails, stop the tick before any further messages. Remove the redundant final save. Keep outage-first order and allow the recommendation attempt after an ordinary outage publish failure.

This reduces known storage-failure exposure; it cannot make an HTTP publish and local file commit atomic. Acceptance followed by a failed acknowledgement save can still duplicate on restart. Do not claim exactly-once delivery or remove the successful-send checkpoints merely to reduce writes.

### F-02 / P2: The decision result can contradict itself, and opening relies on a distant boolean proof

Evidence: `src/lib.rs:160–168`; `src/decision.rs:141–181`.

`Evaluation` independently stores an optional recommendation, close reasons, and opening values. Its type permits Open with close reasons, Close with no reasons, or Hold with opening values. Within `evaluate`, `all_required_fresh` proves six options are present, then six separate `unwrap()` calls recover the values later. These unwraps are currently guarded; this is a fragile relationship, not a demonstrated panic.

The decision function also clones delivery/outage state and writes a schema-version literal that belongs to persistence. That coupling will make new weather rules and state migrations harder to review together.

Remedy: represent the outcome as `Hold`, `Close { reasons }`, or `Open { values }`. Construct opening support only after destructuring complete validated inputs. Pass thresholds and maximum age to the pure evaluator rather than the complete network/credential configuration. Keep the existing comparisons and partial-outage close precedence explicit; a generic rule engine would add complexity here.

### F-03 / P2: Type ownership is centralized in lib.rs while its invariants are scattered

Evidence: `src/config.rs:61–94,115–131`; `src/lib.rs:79–103,105–149`; `src/state.rs:9,55–68`; `src/decision.rs:121`.

Config construction passes fourteen values to a separate validator, then repeats them to construct the object; a Clippy suppression permits the resulting signature. `Config`, its Debug implementation, and thresholds live in `lib.rs` rather than the configuration module. State's version is split between the state module, a decision literal, and test fixtures.

The public default is actually invalid: `DecisionState::default()` produces version 0, while `state::save` accepts only version 1. The probe reproduced `unsupported state schema version 0; supported version is 1`. Normal `run` uses `state::load` and avoids this, so this is a boundary bug rather than a broken startup claim.

Remedy: let `config.rs` own Config/Thresholds and validate the constructed object with `Config::validate(&self)` and `Thresholds::validate(&self)`. Let `state.rs` own durable types, one schema constant, and a valid Default. Re-export these types from `lib.rs` to retain existing import paths. Keep the version-1 serialized shape unchanged. Validate the token's HTTP-header representability at startup instead of discovering a permanent invalid setting on every send.

### F-04 / P2: Provider orchestration adds latency and its normalized result is positional

Evidence: `src/weather.rs:12,19–69,108–134,140–234`; `src/notify.rs:18–22`; `src/runtime.rs:34–49`.

The two independent provider requests run sequentially. Each has a ten-second timeout, so both failures can take approximately twenty seconds before evaluation. Every fetch constructs a client; every notification constructs another client. The production `HttpServices` is a stateless forwarding layer and cannot retain connections or parsed transport settings.

`NormalizedWeather` is five identically typed tuple entries, reproduced in both success and failure paths. AQI and probability normalization also repeat hourly-object, timestamp-array, value-array, and length checks. Changing tuple order compiles while changing meaning.

Remedy: give the existing service boundary actual ownership of long-lived provider and publisher clients, capture their parsed endpoints/authentication at construction, and join the independent provider futures without short-circuiting either result. Replace the tuple with named fields and extract only the shared hourly-series shape validation.

Using `serde_json::Value` is not itself a defect here: independent malformed-field tolerance is required. Do not replace the current parser with whole-response strict deserialization that discards usable weather when one sibling field is malformed. Preserve maximum overlapping probability and latest-at-or-before AQI semantics. The precipitation interval interpretation agrees with [Open-Meteo's definition](https://open-meteo.com/en/docs); live coordinate coverage remains unverified.

### F-05 / P1: A redirect can falsely acknowledge a notification

Evidence: `src/notify.rs:19–22,40–64`.

The publisher uses reqwest's default redirect policy, then accepts the final response's 2xx status. In a local mock, the topic POST returned `302 Location: /login`, the client issued `GET /login`, and that page returned 200. `notify::publish` returned success even though no notification was accepted at the topic. Runtime would then suppress future attempts for that recommendation.

This is supported by the [locked reqwest version's redirect documentation](https://docs.rs/reqwest/0.12.28/reqwest/struct.ClientBuilder.html#method.redirect), which states that redirects are followed by default. The failure was also reproduced against the actual application publisher, not merely inferred from documentation.

Remedy: disable redirects on the publisher client. Require 2xx from the configured publish request itself; return a sanitized failure for every 3xx, including 307/308. Test that the redirect target is never requested and that runtime sent state remains pending.

### F-06 / P1: Quiet hours are checked using the time before network work

Evidence: `src/runtime.rs:65–67,99–106,124,156`.

The clock is sampled once before fetching. That timestamp is later used to permit publication. A fetch beginning at 21:59:59 and completing at 22:00:01 can therefore send inside the configured strict quiet hours. The same problem applies to the second message if the first publication crosses the boundary.

A deterministic probe advanced the injected clock by two seconds during fetch and observed one publish at local 22:00:01. This affects the default configuration; it does not require a custom interval.

Remedy: re-read the clock immediately before each network publication. Keep the observation/evaluation timestamp in the message, and defer a candidate if quiet hours have started. Reevaluate at a later wake rather than persisting a stale message queue. An HTTP request already in flight at 22:00 may finish later; define the application guarantee in terms of when the request begins.

### F-07 / P2: The quiet-end wake is independent only when scheduling starts inside quiet hours

Evidence: `src/runtime.rs:212–241`; related polling update at `src/runtime.rs:195–199`.

`quiet_hours_end_after` returns None whenever the current time is outside quiet hours. With a supported twelve-hour poll interval and a 21:00 Phoenix evaluation, `next_wake_at` returns 09:00 the following day, skipping the required 07:00 evaluation. The probe reproduced 16:00 UTC instead of 14:00 UTC on December 12, 2026. The default fifteen-minute interval usually masks this.

Additionally, `run` advances the next poll using a timestamp captured before the tick. Slow ticks can leave another past-due wake and produce immediate catch-up evaluations. This is source-level analysis; the current tests do not exercise the full sleep loop.

Remedy: compute the next future local quiet-end occurrence regardless of current quiet status, and choose the earlier of it and the next poll. Advance polling using tick completion time, retaining the startup anchor and skipping missed slots. Extract scheduling into its own module and cover daytime scheduling, long intervals, exact boundaries, slow ticks, and daylight-saving transitions. Remove the fallback that silently interprets an unresolved local time as UTC; surface a scheduling error instead.

## Verification and remaining gaps

Observed on Windows using Rust/Cargo 1.100.1 (the binaries are installed under `C:\Users\todd\.cargo\bin` but absent from this shell's PATH):

| Check | Result |
| --- | --- |
| `cargo fmt --check` | Passed |
| `cargo clippy --locked --offline --all-targets -- -D warnings` | Passed |
| `cargo test --locked --offline` | 47 passed: 9 library, 13 decision, 10 runtime integration, 4 notify, 5 state, 6 weather |
| Additional local probes | Reproduced F-01 storage ordering, F-03 invalid default, F-05 redirect false success, F-06 quiet crossing, and F-07 missed morning wake |
| Docker/Compose validation and image build | Unverified; Docker unavailable in this environment |
| Linux test execution | Unverified in this review |
| Live provider payloads; ntfy ACLs; Caddy/Cloudflare; Android receipt | Unverified; no deployment or real messages attempted |

The probe source and scratch manifest are under ignored `target/review-probe/`. Re-run with `cargo run --locked --offline --manifest-path target/review-probe/Cargo.toml --target-dir target`. These are temporary review artifacts, not permanent regression tests or an additional maintained package. The approved implementation should move the scenarios into the ordinary test suite.

At the time of the original review, test weaknesses included: four suites independently construct the same large Config; state and runtime suites duplicate temporary-directory code; the weather mock assumes one TCP read contains the whole request; and no test connects provider normalization through the runtime to an actual mocked publisher. The runtime tests exercise `evaluate_tick` but not the actual sleeping loop. The existing timeout test also spends eleven real seconds waiting for a delayed mock to finish. Shared bounded HTTP fixtures, a small persistence fake, and a scheduler sleep seam address these gaps without a test framework rewrite.

Deployment defaults already include a non-root app, persisted state/auth/cache, deny-all anonymous ntfy access, and no host-published ntfy port. Static inspection does not verify the deployed ACLs or phone delivery. Keep the existing acceptance work explicitly unfinished.

## Proposed cleanup sequence

1. Consolidate fixtures and record a behavior baseline.
2. Repair configuration/state ownership and the invalid default.
3. Repair publisher acceptance, retain clients, and simplify provider orchestration.
4. Introduce typed outcomes and a pure tick plan with one effect executor.
5. Correct scheduling and exercise its actual loop with fake time.
6. Add one offline HTTP lifecycle scenario, run Windows/Linux/container checks, and update operational documentation.

See [the implementation plan](../plan/refactor-weather-bot-cleanup-1.md) for exact tasks, dependencies, acceptance gates, and limits. Phases 1 through 5 and the lifecycle and documentation tasks in phase 6 are implemented; Linux and Docker verification gates remain open.

## Phase 1 verification (2026-12-14)

On Windows with Rust/Cargo 1.100.1, the phase 1 gate passed: `cargo fmt --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, and `cargo test --locked --offline`. All 47 existing tests passed along with the new segmented HTTP request fixture test (48 total). The publisher timeout test retained its ten-second timeout and now aborts and joins the delayed server immediately afterward. Linux execution and Docker validation remain unverified.

## Phase 2 verification (2026-12-14)

On Windows, `cargo fmt --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, and `cargo test --locked --offline` passed. All 51 tests passed, including valid default state persistence, version-1 JSON compatibility, and rejection of a newline in the publisher token. Linux and container checks remain unverified.

## Phase 3 verification (2026-12-14)

On Windows, `cargo fmt --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, and `cargo test --locked --offline` passed. All 58 tests passed. Loopback tests cover redirect rejection without following Location, HTTP failures, concurrent provider initiation, malformed responses, independent provider failures, and hourly-series gaps. Linux and container checks remain unverified.

## Phase 4 verification (2026-12-14)

On Windows, `cargo fmt --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, and `cargo test --locked --offline` passed; all 69 tests passed. Fault-injection tests cover pre-send and acknowledgement-save failures, independent attempts, quiet-hour crossings, redirect rejection, and retry suppression after reload. HTTP acceptance followed by an acknowledgement save failure or process crash can still lead to duplicate delivery after restart; the remote acceptance and local checkpoint are not atomic. Linux and container checks remain unverified.

## Phase 5 verification (2026-12-14)

On Windows, `cargo fmt --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, and `cargo test --locked --offline` passed; all 76 tests passed. Scheduler and loop tests cover daytime morning wakes, coalesced wakes, missed poll slots after slow ticks, midnight, and New York daylight-saving gaps and ambiguities. Linux and container checks remain unverified.

## Phase 6 verification (2026-12-14)

Windows x86-64 (`x86_64-pc-windows-msvc`), rustc 1.100.1 (20ddd0171 2026-11-25), cargo 1.100.1 (3acc79c0c 2026-11-05):

| Check | Observed result |
| --- | --- |
| `cargo fmt --check` | Passed |
| `cargo clippy --locked --offline --all-targets -- -D warnings` | Passed |
| `cargo test --locked --offline` | Passed; 77 tests, including the real-client loopback lifecycle and file-store restart |
| Linux x86-64 Rust checks | Unverified: WSL inventory returned no registered distribution; no Linux runner available |
| `docker compose --env-file .env.example config --quiet` | Unverified: Docker executable unavailable |
| `docker compose --env-file .env.example build app` | Unverified: Docker executable unavailable |
| Live provider, deployed ACL/routing, Android receipt | Unverified; no deployment or live messages attempted |

The version-1 fixture round-trip and root re-exports remain covered; source and
test Rust files are under 1,000 lines; the generated Cargo.lock is 1,413 lines.
No per-tick HTTP client construction,
fourteen-argument validator, positional weather tuple, or duplicate delivery
branches remain. The lifecycle uses loopback endpoints and dummy credentials.
The Linux and Docker gates must be run on suitable hosts before TASK-016 and
TASK-017 can be marked complete.
