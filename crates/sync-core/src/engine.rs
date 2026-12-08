use crate::backup::{atomic_write_bytes, backup_existing_once, sha256_hex};
use crate::config::{AppConfig, LogLevel, SyncState};
use crate::error::SyncResult;
use crate::grid::{HeroGridConfig, HeroGridFile};
use crate::http::{build_http_client, fetch_sync_url, FetchOutcome};
use crate::merge::merge_hero_grids;
use crate::process::is_dota2_running;
use crate::steam::{grid_path_for_profile_checked, resolve_steam_root};
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Default)]
pub struct SyncOptions {
    /// Ignore `defer_while_dota_running` and write even if Dota 2 is open.
    pub force_write: bool,
    /// Ignore cached `ETag` values and re-download all enabled sources.
    pub bypass_etag: bool,
    /// Override process detection (useful for testing).
    pub dota_running_override: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFetchStatus {
    Updated,
    NotModified,
    Disabled,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceSyncReport {
    pub source_id: String,
    pub label: String,
    pub url: String,
    pub status: SourceFetchStatus,
    pub config_count: usize,
    pub patch: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSyncStatus {
    Written,
    UpToDate,
    DeferredDotaRunning,
    SkippedNoSources,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSyncReport {
    pub steam3_id: String,
    pub grid_path: PathBuf,
    pub status: ProfileSyncStatus,
    pub added_tabs: Vec<String>,
    pub updated_tabs: Vec<String>,
    pub removed_tabs: Vec<String>,
    pub preserved_user_tabs: usize,
    pub backup_created: Option<PathBuf>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub dota_running: bool,
    pub deferred_due_to_dota: bool,
    pub sources: Vec<SourceSyncReport>,
    pub profiles: Vec<ProfileSyncReport>,
}

pub struct SyncEngine {
    client: Client,
}

impl SyncEngine {
    pub fn new() -> SyncResult<Self> {
        Ok(Self {
            client: build_http_client()?,
        })
    }

    pub async fn run_sync(
        &self,
        config: &AppConfig,
        state: &mut SyncState,
        options: SyncOptions,
    ) -> SyncResult<SyncReport> {
        let started_at = Utc::now();
        let (steam_root, _) = resolve_steam_root(config.steam_root_override.as_deref())?;

        // 1. Fetch all enabled sources (always safe even if Dota 2 is running).
        let mut source_reports = Vec::new();
        for src in &config.sources {
            if !src.enabled {
                source_reports.push(SourceSyncReport {
                    source_id: src.id.clone(),
                    label: src.label.clone(),
                    url: src.url.clone(),
                    status: SourceFetchStatus::Disabled,
                    config_count: 0,
                    patch: None,
                    error: None,
                });
                continue;
            }

            let runtime = state.sources.entry(src.id.clone()).or_default();
            let etag = if options.bypass_etag || runtime.cached_configs.is_empty() {
                None
            } else {
                runtime.etag.as_deref()
            };

            match fetch_sync_url(&self.client, &src.url, etag, config.allow_custom_hosts).await {
                Ok(FetchOutcome::NotModified) => {
                    runtime.last_checked_at = Some(Utc::now());
                    runtime.last_error = None;
                    source_reports.push(SourceSyncReport {
                        source_id: src.id.clone(),
                        label: src.label.clone(),
                        url: src.url.clone(),
                        status: SourceFetchStatus::NotModified,
                        config_count: runtime.cached_configs.len(),
                        patch: runtime.last_patch.clone(),
                        error: None,
                    });
                }
                Ok(FetchOutcome::Updated { grid, meta }) => {
                    let now = Utc::now();
                    runtime.etag = meta.etag;
                    runtime.last_patch = meta.patch.clone();
                    runtime.last_source_name = meta.source_name;
                    runtime.last_checked_at = Some(now);
                    runtime.last_updated_at = Some(now);
                    runtime.cached_configs = grid.configs;
                    runtime.last_error = None;
                    source_reports.push(SourceSyncReport {
                        source_id: src.id.clone(),
                        label: src.label.clone(),
                        url: src.url.clone(),
                        status: SourceFetchStatus::Updated,
                        config_count: runtime.cached_configs.len(),
                        patch: runtime.last_patch.clone(),
                        error: None,
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    runtime.last_checked_at = Some(Utc::now());
                    runtime.last_error = Some(msg.clone());
                    let config_count = runtime.cached_configs.len();
                    let patch = runtime.last_patch.clone();
                    state.push_log(
                        LogLevel::Error,
                        format!("Source '{}' failed: {}", src.label, msg),
                    );
                    source_reports.push(SourceSyncReport {
                        source_id: src.id.clone(),
                        label: src.label.clone(),
                        url: src.url.clone(),
                        status: SourceFetchStatus::Error,
                        config_count,
                        patch,
                        error: Some(msg),
                    });
                }
            }
        }

        // Prune stale runtime state entries for removed sources.
        let active_source_ids: std::collections::HashSet<&str> =
            config.sources.iter().map(|s| s.id.as_str()).collect();
        state
            .sources
            .retain(|id, _| active_source_ids.contains(id.as_str()));

        // 2. Check Dota 2 running state before touching any disk files.
        let dota_running = options
            .dota_running_override
            .unwrap_or_else(is_dota2_running);
        let should_defer = dota_running && config.defer_while_dota_running && !options.force_write;

        // 3. Apply merged grids to each selected Steam profile.
        let mut profile_reports = Vec::new();
        for steam3_id in &config.selected_profiles {
            let grid_path = match grid_path_for_profile_checked(&steam_root, steam3_id) {
                Ok(p) => p,
                Err(err) => {
                    let msg = err.to_string();
                    state.push_log(LogLevel::Error, format!("Profile '{steam3_id}': {msg}"));
                    profile_reports.push(ProfileSyncReport {
                        steam3_id: steam3_id.clone(),
                        grid_path: PathBuf::new(),
                        status: ProfileSyncStatus::Error,
                        added_tabs: Vec::new(),
                        updated_tabs: Vec::new(),
                        removed_tabs: Vec::new(),
                        preserved_user_tabs: 0,
                        backup_created: None,
                        error: Some(msg),
                    });
                    continue;
                }
            };

            // Collect configs from all enabled sources targeting this profile.
            let mut incoming_configs: Vec<HeroGridConfig> = Vec::new();
            let mut had_source_error = false;
            let mut matching_enabled_sources = 0usize;

            for src in &config.sources {
                if !src.enabled {
                    continue;
                }
                let applies = src.target_profiles.is_empty()
                    || src.target_profiles.iter().any(|p| p == steam3_id);
                if !applies {
                    continue;
                }
                matching_enabled_sources += 1;
                if let Some(rt) = state.sources.get(&src.id) {
                    if rt.last_error.is_some() && rt.cached_configs.is_empty() {
                        had_source_error = true;
                    }
                    incoming_configs.extend(rt.cached_configs.iter().cloned());
                }
            }

            if matching_enabled_sources == 0 || (incoming_configs.is_empty() && had_source_error) {
                profile_reports.push(ProfileSyncReport {
                    steam3_id: steam3_id.clone(),
                    grid_path,
                    status: ProfileSyncStatus::SkippedNoSources,
                    added_tabs: Vec::new(),
                    updated_tabs: Vec::new(),
                    removed_tabs: Vec::new(),
                    preserved_user_tabs: 0,
                    backup_created: None,
                    error: if had_source_error {
                        Some("No cached grid available because source fetch failed".into())
                    } else {
                        None
                    },
                });
                continue;
            }

            // Read existing local grid (if any) to compute diff before deciding whether a write is even needed.
            let existing_grid: Option<HeroGridFile> = if grid_path.exists() {
                match fs::read(&grid_path) {
                    Ok(bytes) if !bytes.is_empty() => match HeroGridFile::parse_local(&bytes) {
                        Ok(g) => Some(g),
                        Err(e) => {
                            // Local file is corrupted; we'll back it up before overwriting.
                            state.push_log(
                                LogLevel::Warning,
                                format!(
                                    "Profile {steam3_id}: existing hero_grid_config.json was unreadable ({e}); backing up before rewrite."
                                ),
                            );
                            None
                        }
                    },
                    _ => None,
                }
            } else {
                None
            };

            let profile_state = state.profiles.entry(steam3_id.clone()).or_default();
            let outcome = merge_hero_grids(
                existing_grid.as_ref(),
                &profile_state.managed_config_names,
                &incoming_configs,
                config.sync_mode,
            );

            if !outcome.changed && grid_path.exists() {
                profile_state.managed_config_names = outcome.managed_config_names;
                profile_state.pending_while_dota_running = false;
                profile_state.last_error = None;
                profile_reports.push(ProfileSyncReport {
                    steam3_id: steam3_id.clone(),
                    grid_path,
                    status: ProfileSyncStatus::UpToDate,
                    added_tabs: Vec::new(),
                    updated_tabs: Vec::new(),
                    removed_tabs: Vec::new(),
                    preserved_user_tabs: outcome.preserved_user_tabs,
                    backup_created: None,
                    error: None,
                });
                continue;
            }

            if should_defer {
                profile_state.pending_while_dota_running = true;
                profile_reports.push(ProfileSyncReport {
                    steam3_id: steam3_id.clone(),
                    grid_path,
                    status: ProfileSyncStatus::DeferredDotaRunning,
                    added_tabs: outcome.added_tabs,
                    updated_tabs: outcome.updated_tabs,
                    removed_tabs: outcome.removed_tabs,
                    preserved_user_tabs: outcome.preserved_user_tabs,
                    backup_created: None,
                    error: None,
                });
                continue;
            }

            // Perform one-time backup (hero_grid_config.backup.json in same folder) + atomic write
            let already_synced =
                profile_state.last_written_hash.is_some() || profile_state.last_synced_at.is_some();
            let backup_created = match backup_existing_once(&grid_path, already_synced) {
                Ok(b) => b,
                Err(err) => {
                    let msg = format!("Backup failed before write: {err}");
                    profile_state.last_error = Some(msg.clone());
                    state.push_log(LogLevel::Error, format!("Profile {steam3_id}: {msg}"));
                    profile_reports.push(ProfileSyncReport {
                        steam3_id: steam3_id.clone(),
                        grid_path,
                        status: ProfileSyncStatus::Error,
                        added_tabs: Vec::new(),
                        updated_tabs: Vec::new(),
                        removed_tabs: Vec::new(),
                        preserved_user_tabs: outcome.preserved_user_tabs,
                        backup_created: None,
                        error: Some(msg),
                    });
                    continue;
                }
            };

            let serialized = match outcome.grid.to_pretty_json() {
                Ok(s) => s,
                Err(err) => {
                    let msg = format!("Failed to serialize hero grid: {err}");
                    profile_state.last_error = Some(msg.clone());
                    profile_reports.push(ProfileSyncReport {
                        steam3_id: steam3_id.clone(),
                        grid_path,
                        status: ProfileSyncStatus::Error,
                        added_tabs: Vec::new(),
                        updated_tabs: Vec::new(),
                        removed_tabs: Vec::new(),
                        preserved_user_tabs: outcome.preserved_user_tabs,
                        backup_created,
                        error: Some(msg),
                    });
                    continue;
                }
            };

            let bytes = serialized.as_bytes();
            match atomic_write_bytes(&grid_path, bytes) {
                Ok(()) => {
                    profile_state.managed_config_names = outcome.managed_config_names;
                    profile_state.last_written_hash = Some(sha256_hex(bytes));
                    profile_state.last_synced_at = Some(Utc::now());
                    profile_state.pending_while_dota_running = false;
                    profile_state.last_error = None;

                    if let Some(ref path) = backup_created {
                        state.push_log(
                            LogLevel::Info,
                            format!(
                                "Profile {steam3_id}: saved one-time backup to {}",
                                path.display()
                            ),
                        );
                    }

                    state.push_log(
                        LogLevel::Success,
                        format!(
                            "Synced profile {} (+{} added, ~{} updated, -{} removed, {} local preserved)",
                            steam3_id,
                            outcome.added_tabs.len(),
                            outcome.updated_tabs.len(),
                            outcome.removed_tabs.len(),
                            outcome.preserved_user_tabs
                        ),
                    );

                    profile_reports.push(ProfileSyncReport {
                        steam3_id: steam3_id.clone(),
                        grid_path,
                        status: ProfileSyncStatus::Written,
                        added_tabs: outcome.added_tabs,
                        updated_tabs: outcome.updated_tabs,
                        removed_tabs: outcome.removed_tabs,
                        preserved_user_tabs: outcome.preserved_user_tabs,
                        backup_created,
                        error: None,
                    });
                }
                Err(err) => {
                    let msg = format!("Write failed: {err}");
                    profile_state.last_error = Some(msg.clone());
                    state.push_log(LogLevel::Error, format!("Profile {steam3_id}: {msg}"));
                    profile_reports.push(ProfileSyncReport {
                        steam3_id: steam3_id.clone(),
                        grid_path,
                        status: ProfileSyncStatus::Error,
                        added_tabs: Vec::new(),
                        updated_tabs: Vec::new(),
                        removed_tabs: Vec::new(),
                        preserved_user_tabs: outcome.preserved_user_tabs,
                        backup_created,
                        error: Some(msg),
                    });
                }
            }
        }

        if should_defer
            && profile_reports
                .iter()
                .any(|p| matches!(p.status, ProfileSyncStatus::DeferredDotaRunning))
        {
            state.push_log(
                LogLevel::Warning,
                "Dota 2 is currently running — grid update deferred until Dota 2 exits.",
            );
        }

        Ok(SyncReport {
            started_at,
            finished_at: Utc::now(),
            dota_running,
            deferred_due_to_dota: should_defer
                && profile_reports
                    .iter()
                    .any(|p| matches!(p.status, ProfileSyncStatus::DeferredDotaRunning)),
            sources: source_reports,
            profiles: profile_reports,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{SyncMode, SyncSource};
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_server(
        payload: Arc<Mutex<(String, String)>>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let payload_clone = payload.clone();
                tokio::spawn(async move {
                    let mut req_buf = vec![0u8; 4096];
                    let n = socket.read(&mut req_buf).await.unwrap_or(0);
                    let req_text = String::from_utf8_lossy(&req_buf[..n]).to_string();
                    let (etag, body) = payload_clone.lock().unwrap().clone();

                    let has_matching_etag = req_text.lines().any(|l| {
                        l.to_ascii_lowercase().starts_with("if-none-match:") && l.contains(&etag)
                    });

                    let response = if has_matching_etag {
                        format!(
                            "HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: {etag}\r\nX-D2PT-Patch: 7.42a\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        (format!("http://{addr}/sync/test.json"), handle)
    }

    #[tokio::test]
    async fn end_to_end_sync_respects_etag_dota_guard_and_user_tabs() {
        let dir = TempDir::new().unwrap();
        let steam = dir.path();
        let cfg_dir = steam.join("userdata/42881877/570/remote/cfg");
        fs::create_dir_all(&cfg_dir).unwrap();

        // Pre-existing user grid
        let user_grid = r#"{
            "version": 3,
            "configs": [
                {
                    "config_name": "My Personal Picks",
                    "categories": [
                        { "category_name": "Favorites", "x_position": 0, "y_position": 0, "width": 300, "height": 200, "hero_ids": [14, 74] }
                    ]
                }
            ]
        }"#;
        fs::write(cfg_dir.join("hero_grid_config.json"), user_grid).unwrap();

        let v1_body = r#"{
            "version": 3,
            "configs": [
                {
                    "config_name": "D2PT Classic",
                    "categories": [
                        { "category_name": "Carry", "x_position": 0, "y_position": 0, "width": 360, "height": 240, "hero_ids": [1, 44, 93] }
                    ]
                }
            ]
        }"#;
        let server_state = Arc::new(Mutex::new(("\"etag-v1\"".to_string(), v1_body.to_string())));
        let (url, handle) = spawn_mock_server(server_state.clone()).await;

        let config = AppConfig {
            steam_root_override: Some(steam.to_path_buf()),
            selected_profiles: vec!["42881877".to_string()],
            sources: vec![SyncSource::new("D2PT Classic", &url)],
            sync_mode: SyncMode::ManagedMerge,
            defer_while_dota_running: true,
            allow_custom_hosts: true,
            ..Default::default()
        };
        let mut state = SyncState::default();
        let engine = SyncEngine::new().unwrap();

        // 1) When Dota 2 is running, sync fetches metadata/cache but defers disk write!
        let r1 = engine
            .run_sync(
                &config,
                &mut state,
                SyncOptions {
                    dota_running_override: Some(true),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(r1.deferred_due_to_dota);
        assert!(matches!(
            r1.profiles[0].status,
            ProfileSyncStatus::DeferredDotaRunning
        ));
        let disk_after_defer: HeroGridFile =
            serde_json::from_slice(&fs::read(cfg_dir.join("hero_grid_config.json")).unwrap())
                .unwrap();
        assert_eq!(disk_after_defer.configs.len(), 1);
        assert_eq!(disk_after_defer.configs[0].config_name, "My Personal Picks");

        // 2) Once Dota 2 closes, sync gets 304 Not Modified from server yet writes cached configs + creates backup!
        let r2 = engine
            .run_sync(
                &config,
                &mut state,
                SyncOptions {
                    dota_running_override: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            r2.sources[0].status,
            SourceFetchStatus::NotModified
        ));
        assert!(matches!(r2.profiles[0].status, ProfileSyncStatus::Written));
        let expected_backup = cfg_dir.join("hero_grid_config.backup.json");
        assert_eq!(
            r2.profiles[0].backup_created.as_deref(),
            Some(expected_backup.as_path())
        );
        assert_eq!(fs::read_to_string(&expected_backup).unwrap(), user_grid);
        assert_eq!(r2.profiles[0].preserved_user_tabs, 1);

        let disk_after_sync: HeroGridFile =
            serde_json::from_slice(&fs::read(cfg_dir.join("hero_grid_config.json")).unwrap())
                .unwrap();
        assert_eq!(disk_after_sync.configs.len(), 2);
        assert_eq!(disk_after_sync.configs[0].config_name, "My Personal Picks");
        assert_eq!(disk_after_sync.configs[1].config_name, "D2PT Classic");

        // 3) Third sync with no changes returns UpToDate with no write.
        let r3 = engine
            .run_sync(
                &config,
                &mut state,
                SyncOptions {
                    dota_running_override: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(matches!(r3.profiles[0].status, ProfileSyncStatus::UpToDate));

        // 4) Subsequent D2PT grid update writes new tabs without overwriting the one-time backup.
        let v2_body = r#"{
            "version": 3,
            "configs": [
                {
                    "config_name": "D2PT Classic",
                    "categories": [
                        { "category_name": "Carry", "x_position": 0, "y_position": 0, "width": 360, "height": 240, "hero_ids": [1, 44, 93, 109] }
                    ]
                }
            ]
        }"#;
        *server_state.lock().unwrap() = ("\"etag-v2\"".to_string(), v2_body.to_string());
        let r4 = engine
            .run_sync(
                &config,
                &mut state,
                SyncOptions {
                    dota_running_override: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(matches!(r4.profiles[0].status, ProfileSyncStatus::Written));
        assert!(r4.profiles[0].backup_created.is_none());
        assert_eq!(fs::read_to_string(&expected_backup).unwrap(), user_grid);

        handle.abort();
    }
}
