mod support;
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};

use window_weather_notifications::{notify::NtfyClient, Config, Notification, Recommendation};

const TOKEN: &str = "publisher-token-secret";

fn config(server: &str) -> Config {
    Config {
        ntfy_base_url: server.to_owned(),
        ntfy_topic: "weather-alerts".into(),
        ntfy_token: TOKEN.into(),
        state_path: "/tmp/state.json".into(),
        ..support::test_config()
    }
}

fn notification(evaluated_at: DateTime<Utc>) -> Notification {
    Notification {
        title: "Close the windows".to_owned(),
        message: "Wind gusts are 32 mph.".to_owned(),
        location: "Coolidge".to_owned(),
        evaluated_at,
        recommendation: Some(Recommendation::Close),
    }
}

async fn mock_server(status: u16, delay: Duration) -> (String, support::http::Server) {
    let server = support::http::Server::start(
        &format!("{status} Mock Response"),
        vec![],
        String::new(),
        delay,
    )
    .await;
    (server.url(), server)
}

#[tokio::test]
async fn publish_sends_bearer_title_location_local_evaluation_time_and_reasons() {
    let (server, task) = mock_server(200, Duration::ZERO).await;
    let evaluated_at = Utc.with_ymd_and_hms(2026, 1, 15, 0, 0, 0).unwrap();
    let mut config = config(&server);
    config.ntfy_topic = "private-weather-topic".to_owned();

    NtfyClient::new(&config)
        .unwrap()
        .publish(&notification(evaluated_at))
        .await
        .unwrap();

    let request = task.join().await;
    assert_eq!(
        request.header("authorization"),
        Some("Bearer publisher-token-secret")
    );
    assert_eq!(request.header("title"), Some("Close the windows"));
    assert!(request.body.contains("Coolidge"));
    assert!(request.body.contains("Close the windows"));
    assert!(request
        .body
        .contains("2026-01-14 17:00:00 -07:00 (America/Phoenix)"));
    assert!(request.body.contains("Wind gusts are 32 mph."));
}

#[tokio::test]
async fn publish_accepts_2xx_and_rejects_non_2xx_without_exposing_token_or_topic_url() {
    let (server, task) = mock_server(202, Duration::ZERO).await;
    NtfyClient::new(&config(&server))
        .unwrap()
        .publish(&notification(Utc::now()))
        .await
        .unwrap();
    let _ = task.join().await;

    let (server, task) = mock_server(500, Duration::ZERO).await;
    let config = config(&server);
    let error = NtfyClient::new(&config)
        .unwrap()
        .publish(&notification(Utc::now()))
        .await
        .unwrap_err()
        .to_string();
    let _ = task.join().await;

    assert!(error.contains("500"));
    assert!(!error.contains(TOKEN));
    assert!(!error.contains(&config.ntfy_topic));
}

#[tokio::test]
async fn publish_times_out_and_redacts_authentication_details() {
    let (server, task) = mock_server(200, Duration::from_secs(11)).await;
    let config = config(&server);

    let error = NtfyClient::new(&config)
        .unwrap()
        .publish(&notification(Utc::now()))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("timed out"));
    assert!(!error.contains(TOKEN));
    assert!(!error.contains(&config.ntfy_topic));

    task.abort().await;
}

#[tokio::test]
async fn test_notification_is_labeled_and_does_not_require_decision_state() {
    let (server, task) = mock_server(204, Duration::ZERO).await;
    let config = config(&server);

    NtfyClient::new(&config)
        .unwrap()
        .publish_test(&config.location_name)
        .await
        .unwrap();

    let request = task.join().await;
    assert_eq!(request.header("title"), Some("Window weather test"));
    assert!(request.body.contains("Test notification sent at "));
    assert!(request
        .body
        .contains("No recommendation or outage state was changed."));
    assert!(request.body.contains("Coolidge"));
}

#[tokio::test]
async fn redirect_responses_are_rejected_without_following_location() {
    for status in [301, 302, 303, 307, 308] {
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let location = format!("http://{}/redirect-target", target.local_addr().unwrap());
        let server = support::http::Server::start(
            &format!("{status} Redirect"),
            vec![("Location", &location)],
            String::new(),
            Duration::ZERO,
        )
        .await;
        let config = config(&server.url());
        let error = NtfyClient::new(&config)
            .unwrap()
            .publish(&notification(Utc::now()))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(&status.to_string()));
        assert!(!error.contains(TOKEN));
        assert!(!error.contains(&config.ntfy_base_url));
        assert!(!error.contains(&config.ntfy_topic));
        server.join().await;
        assert!(
            tokio::time::timeout(Duration::from_millis(100), target.accept())
                .await
                .is_err(),
            "followed redirect {status}"
        );
    }
}

#[tokio::test]
async fn authorization_and_server_failures_are_rejected_and_sanitized() {
    for status in [401, 403, 500] {
        let (server, task) = mock_server(status, Duration::ZERO).await;
        let config = config(&server);
        let error = format!(
            "{:#}",
            NtfyClient::new(&config)
                .unwrap()
                .publish(&notification(Utc::now()))
                .await
                .unwrap_err()
        );
        assert!(error.contains(&status.to_string()));
        assert!(!error.contains(TOKEN));
        assert!(!error.contains(&server));
        assert!(!error.contains(&config.ntfy_topic));
        task.join().await;
    }
}
