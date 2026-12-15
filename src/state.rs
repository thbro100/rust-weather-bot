use anyhow::{anyhow, Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::AsyncWriteExt;

use crate::Recommendation;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DataEpisode {
    pub started_at: DateTime<Utc>,
    pub unavailable_fields: Vec<String>,
    pub notification_sent: bool,
}

/// Durable decision and delivery state. `last_determined` tracks the logical
/// recommendation; `last_successfully_published` tracks ntfy acceptance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecisionState {
    pub schema_version: u32,
    pub last_determined: Option<Recommendation>,
    pub last_successfully_published: Option<Recommendation>,
    pub rain_clear_evaluations: u8,
    pub wind_clear_evaluations: u8,
    pub counters_updated_at: Option<DateTime<Utc>>,
    pub last_evaluated_at: Option<DateTime<Utc>>,
    pub data_episode: Option<DataEpisode>,
}

const STATE_SCHEMA_VERSION: u32 = 1;
impl Default for DecisionState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            last_determined: None,
            last_successfully_published: None,
            rain_clear_evaluations: 0,
            wind_clear_evaluations: 0,
            counters_updated_at: None,
            last_evaluated_at: None,
            data_episode: None,
        }
    }
}

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[async_trait::async_trait]
pub trait StateStore: Send + Sync {
    async fn load(&self) -> Result<DecisionState>;
    async fn save(&self, state: &DecisionState) -> Result<()>;
}

pub struct FileStateStore {
    path: PathBuf,
}
impl FileStateStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}
#[async_trait::async_trait]
impl StateStore for FileStateStore {
    async fn load(&self) -> Result<DecisionState> {
        load(&self.path).await
    }
    async fn save(&self, state: &DecisionState) -> Result<()> {
        save(&self.path, state).await
    }
}

/// Load durable state, returning an empty version-1 state when the file is absent.
pub async fn load(path: impl AsRef<Path>) -> Result<DecisionState> {
    let path = path.as_ref();
    let contents = match tokio::fs::read(path).await {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(DecisionState::default());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("reading state file {}", path.display()));
        }
    };

    let state: DecisionState = serde_json::from_slice(&contents)
        .with_context(|| format!("parsing state file {}", path.display()))?;
    ensure_supported_version(state.schema_version)?;
    Ok(state)
}

/// Save version-1 state using a temporary sibling and an atomic rename.
pub async fn save(path: impl AsRef<Path>, state: &DecisionState) -> Result<()> {
    ensure_supported_version(state.schema_version)?;
    let path = path.as_ref();
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| anyhow!("state path {} has no file name", path.display()))?;

    tokio::fs::create_dir_all(parent)
        .await
        .with_context(|| format!("creating state directory {}", parent.display()))?;

    let temporary_path = create_temporary_path(parent, file_name);
    let result = write_and_replace(&temporary_path, path, state).await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&temporary_path).await;
    }
    result
}

fn ensure_supported_version(version: u32) -> Result<()> {
    if version != STATE_SCHEMA_VERSION {
        anyhow::bail!(
            "unsupported state schema version {version}; supported version is {STATE_SCHEMA_VERSION}"
        );
    }
    Ok(())
}

fn create_temporary_path(parent: &Path, file_name: &std::ffi::OsStr) -> PathBuf {
    let sequence = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut temporary_name = OsString::from(".");
    temporary_name.push(file_name);
    temporary_name.push(format!(".{}.{}.tmp", std::process::id(), sequence));
    parent.join(temporary_name)
}

async fn write_and_replace(
    temporary_path: &Path,
    path: &Path,
    state: &DecisionState,
) -> Result<()> {
    let contents = serde_json::to_vec_pretty(state).context("serializing application state")?;
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temporary_path)
        .await
        .with_context(|| format!("creating temporary state file {}", temporary_path.display()))?;

    file.write_all(&contents)
        .await
        .with_context(|| format!("writing temporary state file {}", temporary_path.display()))?;
    file.flush()
        .await
        .with_context(|| format!("flushing temporary state file {}", temporary_path.display()))?;
    file.sync_all()
        .await
        .with_context(|| format!("syncing temporary state file {}", temporary_path.display()))?;
    drop(file);

    tokio::fs::rename(temporary_path, path)
        .await
        .with_context(|| format!("replacing state file {}", path.display()))
}
