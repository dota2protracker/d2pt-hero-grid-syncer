pub mod backup;
pub mod config;
pub mod engine;
pub mod error;
pub mod grid;
pub mod http;
pub mod merge;
pub mod presets;
pub mod process;
pub mod steam;

pub use backup::{
    backup_existing_once, backup_path_for_grid, list_backups, restore_backup, BackupEntry,
};
pub use config::{
    AppConfig, AppPaths, LogLevel, ProfileRuntimeState, SourceRuntimeState, SyncLogEntry, SyncMode,
    SyncSource, SyncState, UpdateChannel, MAX_SOURCE_LABEL_LEN, MAX_SYNC_SOURCES,
    MIN_AUTO_SYNC_INTERVAL_MINUTES,
};
pub use engine::{
    ProfileSyncReport, ProfileSyncStatus, SourceFetchStatus, SourceSyncReport, SyncEngine,
    SyncOptions, SyncReport,
};
pub use error::{SyncError, SyncResult};
pub use grid::{HeroGridCategory, HeroGridConfig, HeroGridFile, DOTA_GRID_VERSION};
pub use http::{
    fetch_sync_url, is_valid_personal_token, redact_sync_url, resolve_sync_input,
    validate_sync_url, FetchOutcome, RemoteGridMetadata,
};
pub use merge::{merge_hero_grids, MergeOutcome};
pub use presets::{
    builtin_presets, load_presets, parse_and_validate_presets, PresetEntry, PresetsConfigFile,
};
pub use process::is_dota2_running;
pub use steam::{
    detect_steam_root, discover_profiles, grid_path_for_profile, grid_path_for_profile_checked,
    parse_loginusers_vdf, resolve_steam_root, validate_steam3_id, SteamDiscovery, SteamProfile,
};
