use std::time::Duration;

use anyhow::{bail, Context, Result};
use chrono::Utc;
use chrono_tz::Tz;
use reqwest::header::{HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use reqwest::{Client, Url};

use crate::{Config, Notification};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

pub struct NtfyClient {
    client: Client,
    url: Url,
    authorization: HeaderValue,
    timezone: Tz,
}

impl NtfyClient {
    pub fn new(config: &Config) -> Result<Self> {
        if config.ntfy_topic.trim().is_empty() {
            bail!("ntfy topic is empty");
        }
        let url = publish_url(&config.ntfy_base_url, &config.ntfy_topic)?;
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("could not create ntfy HTTP client")?;
        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", config.ntfy_token))
            .map_err(|_| {
                anyhow::anyhow!("ntfy publisher token is not a valid HTTP header value")
            })?;
        authorization.set_sensitive(true);
        Ok(Self {
            client,
            url,
            authorization,
            timezone: config.timezone,
        })
    }

    /// Publish one notification through the configured ntfy server.
    pub async fn publish(&self, notification: &Notification) -> Result<()> {
        let title = HeaderValue::from_bytes(notification.title.as_bytes())
            .context("notification title is not a valid HTTP header value")?;
        let local_evaluation_time = notification.evaluated_at.with_timezone(&self.timezone);
        let body = format!(
            "{}\n{}\nEvaluation time: {} ({})\n\n{}",
            notification.location,
            notification.title,
            local_evaluation_time.format("%Y-%m-%d %H:%M:%S %:z"),
            self.timezone,
            notification.message
        );

        let response = match self
            .client
            .post(self.url.clone())
            .header(AUTHORIZATION, self.authorization.clone())
            .header("Title", title)
            .header(CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(body)
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) if error.is_timeout() => {
                tracing::warn!("ntfy publish request timed out");
                bail!("ntfy publish request timed out");
            }
            Err(_) => {
                // Do not log reqwest errors: they can contain the topic URL.
                tracing::warn!("ntfy publish request failed");
                bail!("ntfy publish request failed");
            }
        };

        let status = response.status();
        if !status.is_success() {
            tracing::warn!(status = %status, "ntfy server rejected publish request");
            bail!("ntfy server returned HTTP status {status}");
        }

        Ok(())
    }

    /// Send a labeled connectivity check without reading or changing application state.
    pub async fn publish_test(&self, location: &str) -> Result<()> {
        let now = Utc::now();
        let local_now = now.with_timezone(&self.timezone);
        let notification = Notification {
            title: "Window weather test".to_owned(),
            message: format!(
                "Test notification sent at {} ({}). No recommendation or outage state was changed.",
                local_now.format("%Y-%m-%d %H:%M:%S %:z"),
                self.timezone
            ),
            location: location.to_owned(),
            evaluated_at: now,
            recommendation: None,
        };

        self.publish(&notification).await
    }
}

fn publish_url(base_url: &str, topic: &str) -> Result<Url> {
    let mut url = crate::config::parse_http_url("NTFY_BASE_URL", base_url)?;

    let mut segments = url
        .path_segments_mut()
        .map_err(|_| anyhow::anyhow!("ntfy base URL cannot accept a topic path"))?;
    segments.pop_if_empty().push(topic);
    drop(segments);
    Ok(url)
}
