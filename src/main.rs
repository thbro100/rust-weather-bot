use anyhow::{bail, Result};
use tracing_subscriber::EnvFilter;

use window_weather_notifications::{notify, runtime, Config};

#[tokio::main]
async fn main() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    if let Err(error) = run_command().await {
        tracing::error!(error = %error, "application command failed");
        std::process::exit(1);
    }
}

async fn run_command() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "run".to_owned());
    if args.next().is_some() {
        bail!("expected at most one command: run or test-notification");
    }

    let config = Config::from_env()?;
    match command.as_str() {
        "run" => runtime::run(&config).await,
        "test-notification" => {
            notify::NtfyClient::new(&config)?
                .publish_test(&config.location_name)
                .await
        }
        _ => bail!("unknown command; expected run or test-notification"),
    }
}
