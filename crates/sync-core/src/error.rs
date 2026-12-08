use thiserror::Error;

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("Invalid sync URL: {0}")]
    InvalidUrl(String),

    #[error("Disallowed sync host '{host}'. Enable custom hosts in settings to sync from non-D2PT domains.")]
    DisallowedHost { host: String },

    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("HTTP server returned status {status} for {url}")]
    HttpStatus { status: u16, url: String },

    #[error("Sync payload exceeded maximum size of {max_bytes} bytes")]
    PayloadTooLarge { max_bytes: usize },

    #[error("Invalid hero_grid_config.json payload: {0}")]
    InvalidGrid(String),

    #[error("JSON parse/serialize error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Filesystem I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Steam directory not found. Please select your Steam folder manually.")]
    SteamNotFound,

    #[error("Steam profile '{0}' not found")]
    ProfileNotFound(String),

    #[error("Invalid Steam profile ID '{0}' (expected a positive numeric Steam3 ID)")]
    InvalidProfileId(String),

    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("No backup found for Steam profile '{0}'")]
    BackupNotFound(String),
}

pub type SyncResult<T> = Result<T, SyncError>;
