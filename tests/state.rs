mod support;
use chrono::{DateTime, Utc};
use support::TestDirectory;
use window_weather_notifications::{state, DataEpisode, DecisionState, Recommendation};

fn timestamp(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("valid test timestamp")
        .with_timezone(&Utc)
}

fn sample_state() -> DecisionState {
    DecisionState {
        schema_version: 1,
        last_determined: Some(Recommendation::Open),
        last_successfully_published: Some(Recommendation::Close),
        rain_clear_evaluations: 1,
        wind_clear_evaluations: 2,
        counters_updated_at: Some(timestamp("2026-12-11T15:00:00Z")),
        last_evaluated_at: Some(timestamp("2026-12-11T15:15:00Z")),
        data_episode: Some(DataEpisode {
            started_at: timestamp("2026-12-11T14:50:00Z"),
            unavailable_fields: vec!["us_aqi".to_owned()],
            notification_sent: true,
        }),
    }
}

#[tokio::test]
async fn absent_file_returns_initial_versioned_state() {
    let directory = TestDirectory::new();
    let loaded = state::load(directory.path().join("state.json"))
        .await
        .expect("absent state should load as initial state");

    assert_eq!(
        loaded,
        DecisionState {
            schema_version: 1,
            ..DecisionState::default()
        }
    );
}

#[tokio::test]
async fn save_and_load_round_trip_and_replace_existing_state() {
    let directory = TestDirectory::new();
    let path = directory.path().join("state.json");
    let original = sample_state();

    state::save(&path, &original)
        .await
        .expect("save first state");
    assert_eq!(
        state::load(&path).await.expect("load first state"),
        original
    );

    let mut updated = original.clone();
    updated.rain_clear_evaluations = 0;
    updated.last_successfully_published = Some(Recommendation::Open);
    state::save(&path, &updated)
        .await
        .expect("atomically replace previous state");
    assert_eq!(
        state::load(&path).await.expect("load updated state"),
        updated
    );
}

#[tokio::test]
async fn corrupt_json_is_an_explicit_error() {
    let directory = TestDirectory::new();
    let path = directory.path().join("state.json");
    tokio::fs::write(&path, b"{not valid json")
        .await
        .expect("write corrupt state fixture");

    let error = state::load(&path)
        .await
        .expect_err("corrupt JSON must fail");
    assert!(error.to_string().contains("parsing state file"));
}

#[tokio::test]
async fn unsupported_schema_is_an_explicit_error() {
    let directory = TestDirectory::new();
    let path = directory.path().join("state.json");
    let mut unsupported = sample_state();
    unsupported.schema_version = 2;
    let contents = serde_json::to_vec(&unsupported).expect("serialize future-version fixture");
    tokio::fs::write(&path, contents)
        .await
        .expect("write future-version state fixture");

    let error = state::load(&path)
        .await
        .expect_err("unsupported schema must fail");
    assert!(error
        .to_string()
        .contains("unsupported state schema version 2"));
}

#[tokio::test]
async fn failed_atomic_replace_keeps_existing_target_and_cleans_temporary_file() {
    let directory = TestDirectory::new();
    let path = directory.path().join("state.json");
    tokio::fs::create_dir(&path)
        .await
        .expect("create directory at destination path");

    let error = state::save(&path, &sample_state())
        .await
        .expect_err("rename over a directory should fail");
    assert!(error.to_string().contains("replacing state file"));
    assert!(tokio::fs::metadata(&path)
        .await
        .expect("destination directory remains")
        .is_dir());

    let mut entries = tokio::fs::read_dir(directory.path())
        .await
        .expect("list test directory");
    let mut count = 0;
    while entries
        .next_entry()
        .await
        .expect("read directory entry")
        .is_some()
    {
        count += 1;
    }
    assert_eq!(
        count, 1,
        "temporary state file should be removed on failure"
    );
}

#[tokio::test]
async fn default_state_can_be_saved_and_loaded() {
    let directory = TestDirectory::new();
    let path = directory.path().join("state.json");
    let state = DecisionState::default();
    assert_eq!(state.schema_version, 1);
    state::save(&path, &state).await.unwrap();
    assert_eq!(state::load(&path).await.unwrap(), state);
}

#[tokio::test]
async fn existing_version_one_json_preserves_fields_and_enum_encodings() {
    let directory = TestDirectory::new();
    let path = directory.path().join("state.json");
    let fixture = serde_json::json!({
        "schema_version": 1,
        "last_determined": "open",
        "last_successfully_published": "close",
        "rain_clear_evaluations": 1,
        "wind_clear_evaluations": 2,
        "counters_updated_at": "2026-12-11T15:00:00Z",
        "last_evaluated_at": "2026-12-11T15:15:00Z",
        "data_episode": {
            "started_at": "2026-12-11T14:50:00Z",
            "unavailable_fields": ["us_aqi"],
            "notification_sent": true
        }
    });
    tokio::fs::write(&path, serde_json::to_vec(&fixture).unwrap())
        .await
        .unwrap();
    let loaded = state::load(&path).await.unwrap();
    assert_eq!(loaded, sample_state());
    state::save(&path, &loaded).await.unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&tokio::fs::read(path).await.unwrap()).unwrap();
    assert_eq!(saved, fixture);
}
