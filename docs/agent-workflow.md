# Agent workflow and review checkpoints

The original feature plan divides work into four phases; the subsequent
[cleanup plan](../plan/refactor-weather-bot-cleanup-1.md) has six phases. Keep
changes small, identify exact files, and preserve the shared contracts in
[`docs/interfaces.md`](interfaces.md). Never place real credentials, domains,
or private subscription URLs in source, examples, test fixtures, or prompts.

## Prompt template

Give an implementation agent a bounded request such as:

> Implement TASK-00X from `plan/feature-window-weather-notifications-1.md`.
> Own only these files: `<list>`. Read `docs/interfaces.md` first. Preserve the
> existing interfaces and requirements. Add offline tests for the behavior.
> Do not use live credentials or modify unrelated files. Report changed files,
> commands and results, assumptions, and unresolved issues.

For integration work, explicitly identify which task outputs are ready and
which files it may edit. Agents should not overwrite another task's files;
report contract mismatches for the owner to resolve.

## Phase checkpoints

1. **Contract:** review the Rust types, module signatures, and requirements
   mapping in `docs/interfaces.md` before parallel module implementation.
2. **Components:** review provider normalization, pure decision rules,
   persistence, and notification publication independently. Require mocked
   endpoints, boundary cases, missing/stale fields, and secret redaction.
3. **Runtime:** review configuration validation, startup polling, quiet-hours
   wakeup, retry replacement, data episodes, and restart behavior as one
   integrated flow.
4. **Deployment:** inspect Dockerfile, Compose, ntfy ACL configuration, and
   deployment instructions. Keep actual host setup and Android delivery as an
   explicit acceptance exercise.

At each checkpoint, ask the agent to state what it changed, which requirements
it covers, what it ran, and what remains unverified. Review the diff yourself
before moving to the next phase.

## Inspecting changes

Use these commands from the repository root:

```sh
git status --short
git diff --check
git diff --stat
git diff
```

Read every changed file, check that examples contain no real secrets, and
confirm tests cover the stated behavior rather than only compiling the code.
For Rust changes, run `cargo fmt --check`,
`cargo clippy --locked --offline --all-targets -- -D warnings`, and
`cargo test --locked --offline`. For deployment
changes, run Compose config validation with dummy nonsecret values and build
the image on a Docker host. A configuration render or successful image build
does not verify DNS, Caddy streaming, ntfy authentication, or Android delivery.

## Project commands and data sources

The `run` command starts scheduled evaluations. `test-notification` sends a
labeled message without reading or changing recommendation state. The runtime saves planned state before publishing and checkpoints each
successful acknowledgement; a crash after remote acceptance and before its
checkpoint can cause a duplicate. Rust tests use offline fixtures and fake time; the separate live Open-Meteo check verifies
that configured fields and timestamps are available but does not assert a
particular weather value.

Forecasts and AQI are model data, not local sensor readings. No sensor reports
window position. Open-Meteo's data are CC BY 4.0 and require appropriate credit
and a license link when redistributed. Refer to its
[license and provider credits](https://open-meteo.com/en/license),
[weather API](https://open-meteo.com/en/docs), and
[air-quality API](https://open-meteo.com/en/docs/air-quality-api).

The 2026-12-14 Windows checks passed; Linux and Docker checks remain unverified.
See the [review](code-quality-review-2026-12-11.md) for results and remaining
live acceptance work.
