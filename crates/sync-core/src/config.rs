use crate::backup::atomic_write_bytes;
use crate::error::SyncResult;
use crate::grid::HeroGridConfig;
use chrono::{DateTime, Utc};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const MAX_SYNC_SOURCES: usize = 20;
pub const MAX_SOURCE_LABEL_LEN: usize = 80;
pub const MIN_AUTO_SYNC_INTERVAL_MINUTES: u32 = 5;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    /// Only update/add/remove tabs owned by configured Sync URLs; preserve user's own local tabs.
    #[default]
    ManagedMerge,
    /// Replace the entire `configs` list in `hero_grid_config.json`.
    ReplaceAll,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    Stable,
    Rc,
    #[default]
    Beta,
}

impl UpdateChannel {
    pub fn manifest_url(&self) -> &'static str {
        match self {
            UpdateChannel::Stable => {
                "https://github.com/dota2protracker/d2pt-hero-grid-syncer/releases/latest/download/latest.json"
            }
            UpdateChannel::Rc => {
                "https://github.com/dota2protracker/d2pt-hero-grid-syncer/releases/download/channel-rc/latest.json"
            }
            UpdateChannel::Beta => {
                "https://github.com/dota2protracker/d2pt-hero-grid-syncer/releases/download/channel-beta/latest.json"
            }
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            UpdateChannel::Stable => "stable",
            UpdateChannel::Rc => "rc",
            UpdateChannel::Beta => "beta",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSource {
    pub id: String,
    pub label: String,
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Empty means "sync to all selected Steam profiles".
    /// Non-empty restricts this source to the listed Steam3 profile IDs.
    #[serde(default)]
    pub target_profiles: Vec<String>,
}

impl SyncSource {
    pub fn new(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            label: label.into(),
            url: url.into(),
            enabled: true,
            target_profiles: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub steam_root_override: Option<PathBuf>,
    #[serde(default)]
    pub selected_profiles: Vec<String>,
    #[serde(default)]
    pub sources: Vec<SyncSource>,
    #[serde(default)]
    pub sync_mode: SyncMode,
    #[serde(default = "default_interval_minutes")]
    pub sync_interval_minutes: u32,
    #[serde(default = "default_true")]
    pub defer_while_dota_running: bool,
    #[serde(default)]
    pub launch_on_startup: bool,
    #[serde(default)]
    pub allow_custom_hosts: bool,
    #[serde(default)]
    pub update_channel: UpdateChannel,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            steam_root_override: None,
            selected_profiles: Vec::new(),
            sources: Vec::new(),
            sync_mode: SyncMode::ManagedMerge,
            sync_interval_minutes: default_interval_minutes(),
            defer_while_dota_running: true,
            launch_on_startup: false,
            allow_custom_hosts: false,
            update_channel: UpdateChannel::Beta,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceRuntimeState {
    pub etag: Option<String>,
    pub last_patch: Option<String>,
    pub last_source_name: Option<String>,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub cached_configs: Vec<HeroGridConfig>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProfileRuntimeState {
    #[serde(default)]
    pub managed_config_names: Vec<String>,
    pub last_written_hash: Option<String>,
    pub last_synced_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub pending_while_dota_running: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncLogEntry {
    pub timestamp: DateTime<Utc>,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncState {
    #[serde(default)]
    pub sources: HashMap<String, SourceRuntimeState>,
    #[serde(default)]
    pub profiles: HashMap<String, ProfileRuntimeState>,
    #[serde(default)]
    pub history: Vec<SyncLogEntry>,
}

const MAX_HISTORY_ENTRIES: usize = 100;

impl SyncState {
    pub fn push_log(&mut self, level: LogLevel, message: impl Into<String>) {
        self.history.insert(
            0,
            SyncLogEntry {
                timestamp: Utc::now(),
                level,
                message: message.into(),
            },
        );
        if self.history.len() > MAX_HISTORY_ENTRIES {
            self.history.truncate(MAX_HISTORY_ENTRIES);
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_file: PathBuf,
    pub state_file: PathBuf,
    pub presets_file: PathBuf,
}

impl AppPaths {
    pub fn default_paths() -> Self {
        if let Some(proj) = ProjectDirs::from("com", "dota2protracker", "D2PTHeroGridSync") {
            return Self {
                config_file: proj.config_dir().join("config.json"),
                state_file: proj.data_local_dir().join("state.json"),
                presets_file: proj.config_dir().join("presets.json"),
            };
        }
        let base = PathBuf::from(".d2pt-hero-grid-sync");
        Self {
            config_file: base.join("config.json"),
            state_file: base.join("state.json"),
            presets_file: base.join("presets.json"),
        }
    }

    pub fn in_dir(dir: &Path) -> Self {
        Self {
            config_file: dir.join("config.json"),
            state_file: dir.join("state.json"),
            presets_file: dir.join("presets.json"),
        }
    }

    pub fn load_config(&self) -> SyncResult<AppConfig> {
        if !self.config_file.exists() {
            return Ok(AppConfig::default());
        }
        let bytes = fs::read(&self.config_file)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn save_config(&self, config: &AppConfig) -> SyncResult<()> {
        let bytes = serde_json::to_vec_pretty(config)?;
        atomic_write_bytes(&self.config_file, &bytes)
    }

    pub fn load_state(&self) -> SyncResult<SyncState> {
        if !self.state_file.exists() {
            return Ok(SyncState::default());
        }
        let bytes = fs::read(&self.state_file)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn save_state(&self, state: &SyncState) -> SyncResult<()> {
        let bytes = serde_json::to_vec_pretty(state)?;
        atomic_write_bytes(&self.state_file, &bytes)
    }
}

fn default_true() -> bool {
    true
}

fn default_interval_minutes() -> u32 {
    30
}
