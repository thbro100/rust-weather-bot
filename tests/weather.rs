mod support;
use chrono::{DateTime, Utc};
use serde_json::json;

use window_weather_notifications::{weather, Config, Field};

const NOW: &str = "2025-01-01T00:30:00Z";

fn config(forecast_endpoint: String, air_quality_endpoint: String) -> Config {
    Config {
        forecast_endpoint,
        air_quality_endpoint,
        ntfy_topic: "test".into(),
        ntfy_token: "not-a-real-token".into(),
        state_path: "/tmp/state.json".into(),
        ..support::test_config()
    }
}

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(NOW)
        .unwrap()
        .with_timezone(&Utc)
}

fn weather_payload() -> serde_json::Value {
    json!({
        "current": {
            "time": "2025-01-01T00:00",
            "temperature_2m": 70.5,
            "precipitation": 0.0,
            "wind_speed_10m": 4.2,
            "wind_gusts_10m": 6.1
        },
        "hourly": {
            "time": [
                "2024-12-31T23:00", "2025-01-01T00:00",
                "2025-01-01T01:00", "2025-01-01T02:00"
            ],
            "precipitation_probability": [0, 10, 50, 80]
        }
    })
}

fn air_quality_payload() -> serde_json::Value {
    json!({
        "hourly": {
            "time": ["2024-12-31T23:00", "2025-01-01T00:00", "2025-01-01T01:00"],
            "us_aqi": [35, 42, 75]
        }
    })
}

async fn mock_server(body: String, status: &str) -> (String, support::http::Server) {
    let server = support::http::Server::start(
        status,
        vec![("Content-Type", "application/json")],
        body,
        std::time::Duration::ZERO,
    )
    .await;
    (format!("{}/v1", server.url()), server)
}

fn assert_available<T: std::fmt::Debug>(field: &Field<T>) {
    assert!(
        matches!(field, Field::Available { .. }),
        "expected available field, got {field:?}"
    );
}

#[tokio::test]
async fn requests_required_units_and_maps_provider_times_and_hourly_buckets() {
    let (weather_url, weather_task) = mock_server(weather_payload().to_string(), "200 OK").await;
    let (air_url, air_task) = mock_server(air_quality_payload().to_string(), "200 OK").await;

    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(now())
        .await
        .unwrap();

    match observation.temperature_f {
        Field::Available {
            value, observed_at, ..
        } => {
            assert_eq!(value, 70.5);
            assert_eq!(
                observed_at,
                DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z")
                    .unwrap()
                    .to_utc()
            );
        }
        other => panic!("unexpected temperature field: {other:?}"),
    }
    match observation.precipitation_probability_pct {
        Field::Available {
            value,
            observed_at,
            valid_through: Some(valid_through),
        } => {
            // Open-Meteo labels this value as the preceding-hour probability.
            // The 01:00 bucket covers (00:00, 01:00], the 02:00 bucket covers
            // (01:00, 02:00]; both overlap (00:30, 01:30], so the maximum is 80.
            assert_eq!(value, 80.0);
            assert_eq!(observed_at, now());
            assert_eq!(valid_through, now() + chrono::Duration::hours(1));
        }
        other => panic!("unexpected precipitation probability field: {other:?}"),
    }
    match observation.us_aqi {
        Field::Available {
            value, observed_at, ..
        } => {
            assert_eq!(value, 42);
            assert_eq!(
                observed_at,
                DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z")
                    .unwrap()
                    .to_utc()
            );
        }
        other => panic!("unexpected AQI field: {other:?}"),
    }
    assert_available(&observation.precipitation_mm);
    assert_available(&observation.wind_mph);
    assert_available(&observation.wind_gust_mph);

    let weather_request = weather_task.join().await.raw;
    let air_request = air_task.join().await.raw;
    let request_path = weather_request.split_whitespace().nth(1).unwrap();
    let request_url = reqwest::Url::parse(&format!("http://localhost{request_path}")).unwrap();
    let weather_query = request_url
        .query_pairs()
        .into_owned()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(weather_query["temperature_unit"], "fahrenheit");
    assert_eq!(weather_query["wind_speed_unit"], "mph");
    assert_eq!(weather_query["timezone"], "GMT");
    assert_eq!(
        weather_query["current"],
        "temperature_2m,precipitation,wind_speed_10m,wind_gusts_10m"
    );
    assert_eq!(weather_query["hourly"], "precipitation_probability");
    assert_eq!(weather_query["latitude"], "32.977839");
    assert_eq!(weather_query["longitude"], "-111.517624");
    assert!(air_request.contains("hourly=us_aqi"));
    assert!(air_request.contains("timezone=GMT"));
}

#[tokio::test]
async fn null_or_missing_provider_values_are_independently_unavailable() {
    let mut weather = weather_payload();
    weather["current"]["precipitation"] = serde_json::Value::Null;
    weather["current"]
        .as_object_mut()
        .unwrap()
        .remove("wind_gusts_10m");
    weather["hourly"]["precipitation_probability"][2] = serde_json::Value::Null;
    let (weather_url, weather_task) = mock_server(weather.to_string(), "200 OK").await;
    let (air_url, air_task) = mock_server(air_quality_payload().to_string(), "200 OK").await;

    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(now())
        .await
        .unwrap();
    let _ = weather_task.join().await;
    let _ = air_task.join().await;

    assert_available(&observation.temperature_f);
    assert!(matches!(
        observation.precipitation_mm,
        Field::Unavailable { .. }
    ));
    assert_available(&observation.wind_mph);
    assert!(matches!(
        observation.wind_gust_mph,
        Field::Unavailable { .. }
    ));
    // The null probability is for the 01:00 bucket, which overlaps the horizon.
    assert!(matches!(
        observation.precipitation_probability_pct,
        Field::Unavailable { .. }
    ));
    assert_available(&observation.us_aqi);
}

#[tokio::test]
async fn failed_weather_endpoint_does_not_discard_aqi_from_other_endpoint() {
    let (weather_url, weather_task) = mock_server("{}".to_owned(), "503 Service Unavailable").await;
    let (air_url, air_task) = mock_server(air_quality_payload().to_string(), "200 OK").await;

    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(now())
        .await
        .unwrap();
    let _ = weather_task.join().await;
    let _ = air_task.join().await;

    assert!(matches!(
        observation.temperature_f,
        Field::Unavailable { .. }
    ));
    assert!(matches!(
        observation.precipitation_probability_pct,
        Field::Unavailable { .. }
    ));
    assert_eq!(
        observation.us_aqi,
        Field::available(
            42,
            DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z")
                .unwrap()
                .to_utc()
        )
    );
}

#[tokio::test]
async fn incomplete_probability_horizon_is_unavailable() {
    let mut weather = weather_payload();
    weather["hourly"]["time"] = json!(["2025-01-01T01:00"]);
    weather["hourly"]["precipitation_probability"] = json!([60]);
    let (weather_url, weather_task) = mock_server(weather.to_string(), "200 OK").await;
    let (air_url, air_task) = mock_server(air_quality_payload().to_string(), "200 OK").await;

    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(now())
        .await
        .unwrap();
    let _ = weather_task.join().await;
    let _ = air_task.join().await;

    assert!(matches!(
        observation.precipitation_probability_pct,
        Field::Unavailable { .. }
    ));
}

#[tokio::test]
async fn exact_hour_boundary_excludes_the_ending_bucket_and_includes_the_next() {
    let evaluated_at = DateTime::parse_from_rfc3339("2025-01-01T01:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let mut weather = weather_payload();
    weather["hourly"]["time"] = json!(["2025-01-01T01:00", "2025-01-01T02:00"]);
    weather["hourly"]["precipitation_probability"] = json!([99, 60]);
    let mut air = air_quality_payload();
    air["hourly"]["time"] = json!(["2025-01-01T00:00", "2025-01-01T01:00", "2025-01-01T02:00"]);
    air["hourly"]["us_aqi"] = json!([30, 40, 90]);
    let (weather_url, weather_task) = mock_server(weather.to_string(), "200 OK").await;
    let (air_url, air_task) = mock_server(air.to_string(), "200 OK").await;

    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(evaluated_at)
        .await
        .unwrap();
    let _ = weather_task.join().await;
    let _ = air_task.join().await;

    assert_eq!(
        observation.precipitation_probability_pct,
        Field::forecast(
            60.0,
            evaluated_at,
            evaluated_at + chrono::Duration::hours(1)
        )
    );
    assert_eq!(observation.us_aqi, Field::available(40, evaluated_at));
}

#[tokio::test]
async fn aqi_uses_latest_hour_at_or_before_evaluation_and_missing_latest_is_unavailable() {
    let mut air = air_quality_payload();
    air["hourly"]["time"] = json!(["2024-12-31T23:00", "2025-01-01T00:00", "2025-01-01T01:00"]);
    air["hourly"]["us_aqi"] = json!([35, null, 75]);
    let (weather_url, weather_task) = mock_server(weather_payload().to_string(), "200 OK").await;
    let (air_url, air_task) = mock_server(air.to_string(), "200 OK").await;

    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(now())
        .await
        .unwrap();
    let _ = weather_task.join().await;
    let _ = air_task.join().await;

    assert!(matches!(observation.us_aqi, Field::Unavailable { .. }));
}

#[tokio::test]
async fn mock_captures_segmented_headers_and_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let server =
        support::http::Server::start("200 OK", vec![], "ok".into(), std::time::Duration::ZERO)
            .await;
    let address = server.url().trim_start_matches("http://").to_owned();
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"POST /v1 HTTP/1.1\r\nContent-Len")
        .await
        .unwrap();
    let mut byte = [0; 1];
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), stream.read(&mut byte))
            .await
            .is_err()
    );
    stream
        .write_all(b"gth: 11\r\nX-Test: yes\r\n\r\nhello ")
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), stream.read(&mut byte))
            .await
            .is_err()
    );
    stream.write_all(b"world").await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let request = server.join().await;
    assert_eq!(request.header("x-test"), Some("yes"));
    assert_eq!(request.body, "hello world");
    assert!(response.ends_with("\r\n\r\nok"));
}

#[tokio::test]
async fn failed_or_invalid_air_quality_keeps_weather_fields() {
    for (body, status) in [("{}", "503 Service Unavailable"), ("{invalid", "200 OK")] {
        let (weather_url, weather_task) =
            mock_server(weather_payload().to_string(), "200 OK").await;
        let (air_url, air_task) = mock_server(body.into(), status).await;
        let observation = weather::WeatherClient::new(&config(weather_url, air_url))
            .unwrap()
            .fetch(now())
            .await
            .unwrap();
        weather_task.join().await;
        air_task.join().await;
        assert_available(&observation.temperature_f);
        assert_available(&observation.precipitation_probability_pct);
        assert!(matches!(observation.us_aqi, Field::Unavailable { .. }));
    }
}

#[tokio::test]
async fn invalid_weather_json_does_not_discard_air_quality() {
    let (weather_url, weather_task) = mock_server("{invalid".into(), "200 OK").await;
    let (air_url, air_task) = mock_server(air_quality_payload().to_string(), "200 OK").await;
    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(now())
        .await
        .unwrap();
    weather_task.join().await;
    air_task.join().await;
    assert!(matches!(
        observation.temperature_f,
        Field::Unavailable { .. }
    ));
    assert_available(&observation.us_aqi);
}

#[tokio::test]
async fn mismatched_hourly_series_preserve_unrelated_fields() {
    let mut weather = weather_payload();
    weather["current"]["wind_gusts_10m"] = json!("malformed");
    weather["hourly"]["precipitation_probability"] = json!([10]);
    let mut air = air_quality_payload();
    air["hourly"]["us_aqi"] = json!([35]);
    let (weather_url, weather_task) = mock_server(weather.to_string(), "200 OK").await;
    let (air_url, air_task) = mock_server(air.to_string(), "200 OK").await;
    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(now())
        .await
        .unwrap();
    weather_task.join().await;
    air_task.join().await;
    assert_available(&observation.temperature_f);
    assert_available(&observation.wind_mph);
    assert!(matches!(
        observation.wind_gust_mph,
        Field::Unavailable { .. }
    ));
    assert!(matches!(
        observation.precipitation_probability_pct,
        Field::Unavailable { .. }
    ));
    assert!(matches!(observation.us_aqi, Field::Unavailable { .. }));
}

#[tokio::test]
async fn probability_gap_inside_horizon_is_unavailable() {
    let mut weather = weather_payload();
    weather["hourly"]["time"] = json!(["2025-01-01T01:00", "2025-01-01T02:30"]);
    weather["hourly"]["precipitation_probability"] = json!([30, 40]);
    let (weather_url, weather_task) = mock_server(weather.to_string(), "200 OK").await;
    let (air_url, air_task) = mock_server(air_quality_payload().to_string(), "200 OK").await;
    let observation = weather::WeatherClient::new(&config(weather_url, air_url))
        .unwrap()
        .fetch(now())
        .await
        .unwrap();
    weather_task.join().await;
    air_task.join().await;
    assert!(matches!(
        observation.precipitation_probability_pct,
        Field::Unavailable { .. }
    ));
    assert_available(&observation.temperature_f);
}

#[tokio::test]
async fn both_provider_requests_start_before_either_response() {
    use tokio::{io::AsyncWriteExt, net::TcpListener};
    let weather_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let air_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let weather_url = format!("http://{}/v1", weather_listener.local_addr().unwrap());
    let air_url = format!("http://{}/v1", air_listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (weather_result, air_result) =
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                tokio::join!(weather_listener.accept(), air_listener.accept())
            })
            .await
            .expect("both requests should start before either response");
        let (mut weather_stream, _) = weather_result.unwrap();
        let (mut air_stream, _) = air_result.unwrap();
        let _ = tokio::join!(
            support::http::read_request(&mut weather_stream),
            support::http::read_request(&mut air_stream)
        );
        for (stream, body) in [
            (&mut weather_stream, weather_payload().to_string()),
            (&mut air_stream, air_quality_payload().to_string()),
        ] {
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let client = weather::WeatherClient::new(&config(weather_url, air_url)).unwrap();
    let result = tokio::time::timeout(std::time::Duration::from_secs(4), client.fetch(now()))
        .await
        .expect("concurrent fetch timed out")
        .unwrap();
    server.await.unwrap();
    assert_available(&result.temperature_f);
    assert_available(&result.us_aqi);
}
