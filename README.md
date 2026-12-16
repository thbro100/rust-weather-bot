# Window Weather Notifications

A small Rust service evaluates forecast conditions for one configured home
location and sends a window recommendation to a private ntfy topic. The first
deployment targets one Android recipient. The service models outdoor
conditions; it has no indoor sensors, window sensors, or smart-home control,
and it cannot tell whether a window is actually open.

## Architecture

```text
Open-Meteo forecast + air quality
              |
              v
     Rust evaluator / state
              |
       private app network
              v
       self-hosted ntfy <--- Caddy HTTPS <--- Android ntfy app
```

`src/config.rs` owns validated settings. `src/weather.rs` fetches the two
providers concurrently using a reusable client; `src/decision.rs` evaluates
the rules and `src/tick.rs` plans current notifications. `src/state.rs`
persists versioned state, `src/notify.rs` publishes through a reusable client,
and `src/scheduling.rs` and `src/runtime.rs` schedule and execute ticks.

## Recommendation rules

Any fresh close trigger takes precedence. Open only becomes eligible when all
required readings are fresh and complete, temperature and AQI are in the open
range, and rain and wind each have two consecutive clear evaluations. Missing
or stale values never count as zero and never justify opening. Quiet hours are
22:00–07:00 in `America/Los_Angeles` by default; while quiet, only the latest still
applicable alert is considered after a fresh morning evaluation.

| Input | Close rule | Open condition |
| --- | --- | --- |
| Temperature | below 58°F or above 77°F | 60–75°F inclusive |
| Current precipitation | above 0 mm | clear for two checks |
| Next-hour precipitation probability | 50% or higher | clear for two checks |
| Sustained wind | 20 mph or higher | below threshold for two checks |
| Wind gusts | 30 mph or higher | below threshold for two checks |
| US AQI | 101 or higher | 90 or lower |

Temperature and AQI hysteresis bands hold the last determined state. Only a
changed recommendation is published. A failed send is retried only while it
remains current; state tracks server acceptance, not delivery or display on
the phone. State is saved before sending and after each accepted message. If
acceptance succeeds but its checkpoint fails, a restart can send a duplicate.
No new request starts during quiet hours; one already in flight may finish.
The 12-hour ntfy cache can replay older messages after a reconnect.

Weather and AQI are forecast/model products, not measurements at the house.
Open-Meteo aggregates data from multiple national weather services and
Copernicus atmospheric services. The data are offered under CC BY 4.0; provide
credit and link the license when sharing the data. This software's output is
modified into threshold-based recommendations and is not endorsed by those
providers. See [Open-Meteo's license and source credits](https://open-meteo.com/en/license),
[forecast API](https://open-meteo.com/en/docs), and
[air-quality API](https://open-meteo.com/en/docs/air-quality-api).

## Configuration

For Compose, copy `.env.example` to an untracked local `.env`. It contains safe
defaults and no credentials. Compose interpolates that file; copying it does not
load variables into a native process. The deployment process and exact ntfy account provisioning
steps are in [docs/deployment.md](docs/deployment.md). Important values:

- `LATITUDE`, `LONGITUDE`, `LOCATION_NAME`, `TIMEZONE`: configured point and
  display settings. Defaults target approximate Los Angeles, California coordinates.
- `POLL_INTERVAL_SECONDS`, `QUIET_HOURS_START`, `QUIET_HOURS_END`: schedule.
- `CLOSE_*` and `OPEN_*`: recommendation thresholds.
- `NTFY_PUBLIC_URL`, `NTFY_HOST_PORT`: public server URL and host HTTP port
  for Caddy to proxy (default 8080).
- `NTFY_TOPIC`, `NTFY_TOKEN`: private topic and publisher token. Keep the token
  in the host's untracked `.env` file for Compose, or in the native process environment.

Compose overrides the app's ntfy URL to `http://ntfy:80` over the internal
network. Set `NTFY_BASE_URL` to your public HTTPS server if running the Rust
binary directly on a host.

## Run

For a native Windows run, set nonsecret variables in the PowerShell process:

```powershell
$env:NTFY_BASE_URL = 'https://ntfy.example.invalid' # Replace with your server
$env:NTFY_TOPIC = 'window-weather'
$env:STATE_PATH = Join-Path $env:USERPROFILE 'window-weather-state.json'
```

Provide `NTFY_TOKEN` in that same process environment through your secret
manager without echoing it or copying it into source. Then run:

```powershell
cargo run -- run
# Or send a labeled connectivity check without reading or writing state:
cargo run -- test-notification
```

Build and run the container stack on its Linux host after following the
deployment guide:

```sh
docker compose config --quiet
docker compose pull
docker compose up -d
docker compose logs -f app ntfy
```

The Compose project uses named volumes for application state, ntfy cache, and
ntfy authentication. `docker compose down` keeps those volumes; do not use
`docker compose down --volumes` unless intentionally deleting that data.

## Offline verification

Run the Rust checks without real endpoints or credentials:

```sh
cargo fmt --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline
```

The provider, decision, persistence, publisher, and runtime tests use fixtures,
temporary state files, and mock HTTP. Deployment checks use nonsecret dummy
values:

```sh
NTFY_TOKEN=dummy-token NTFY_TOPIC=dummy-topic NTFY_PUBLIC_URL=https://ntfy.example.invalid docker compose --env-file .env.example config --quiet
docker build --tag window-weather-notifications:local .
```

Compose configuration validation does not contact live APIs. The host acceptance
steps and live provider coverage check are documented as separate checks; do
not report them as passed until actually run.

The Windows Rust checks passed on 2026-12-14. Linux execution and Docker
validation/build remain unverified; see the [review](docs/code-quality-review-2026-12-11.md).

## CI and image publishing

GitHub Actions runs on pushes, pull requests, and manual dispatch. It checks
formatting, builds all Rust targets, runs Clippy and tests, then validates the
Compose configuration and builds and smoke-tests the Docker image. Each successful
push publishes that tested image to GitHub Container Registry as
`ghcr.io/<owner>/<repository>:<commit-sha>`. Pushes to `main` also update
`:latest`. Pull requests and manual runs do not publish. The workflow uses the repository's `GITHUB_TOKEN`
with package write permission; package visibility and access are managed in
GitHub Packages. Publishing an image does not deploy it to the Linux host.
Compose pulls `ghcr.io/thbro100/rust-weather-bot:latest`; it runs the latest
published image, so local source changes require a new published image. If the
package is private, authenticate to GHCR on the Docker host before pulling.

If publishing logs in successfully but the push is denied, check the existing
container package's settings on GitHub. Under **Manage Actions access**, add
this repository with **Write** or **Admin** access. Alternatively, connect the
package to the repository and explicitly enable inherited permissions. A package
that was published previously can retain its own permissions even after it is
connected. The image's source label helps link newly published packages, but
cannot grant the workflow access to an existing package it cannot push. After
fixing access, rerun the failed push workflow. See GitHub's
[package access documentation](https://docs.github.com/en/packages/learn-github-packages/configuring-a-packages-access-control-and-visibility).
