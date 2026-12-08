use crate::error::{SyncError, SyncResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub const BACKUP_SUFFIX: &str = ".backup.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupEntry {
    pub filename: String,
    pub path: PathBuf,
    pub is_initial: bool,
    pub size_bytes: u64,
    pub created_at: Option<DateTime<Utc>>,
}

/// Returns the sibling backup path in the same folder as `grid_path`,
/// e.g. `hero_grid_config.json` -> `hero_grid_config.backup.json`.
pub fn backup_path_for_grid(grid_path: &Path) -> PathBuf {
    let parent = grid_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = grid_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("hero_grid_config");
    parent.join(format!("{stem}{BACKUP_SUFFIX}"))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Save a one-time backup of `grid_path` as `<stem>.backup.json` in the same folder.
///
/// Does nothing (returns `Ok(None)`) if:
/// - `already_synced` is true (this profile was already written by D2PT sync),
/// - the `.backup.json` file already exists, or
/// - `grid_path` does not exist or is empty.
pub fn backup_existing_once(grid_path: &Path, already_synced: bool) -> SyncResult<Option<PathBuf>> {
    if already_synced || !grid_path.exists() {
        return Ok(None);
    }

    let dest = backup_path_for_grid(grid_path);
    if dest.exists() {
        return Ok(None);
    }

    let grid_meta = match fs::symlink_metadata(grid_path) {
        Ok(m) => m,
        Err(_) => return Ok(None),
    };
    if grid_meta.file_type().is_symlink() || !grid_meta.is_file() {
        return Ok(None);
    }

    let existing_bytes = fs::read(grid_path)?;
    if existing_bytes.is_empty() {
        return Ok(None);
    }

    let parent = dest.parent().ok_or_else(|| {
        SyncError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Backup path has no parent directory",
        ))
    })?;
    fs::create_dir_all(parent)?;

    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(&existing_bytes)?;
    tmp.as_file().sync_all()?;
    match tmp.persist_noclobber(&dest) {
        Ok(_) => Ok(Some(dest)),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(SyncError::Io(e.error)),
    }
}

/// Atomically write bytes to `target_path` by writing to a temp file in the same directory
/// and persisting (renaming) it over the target.
pub fn atomic_write_bytes(target_path: &Path, bytes: &[u8]) -> SyncResult<()> {
    let parent = target_path.parent().ok_or_else(|| {
        SyncError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Target path has no parent directory",
        ))
    })?;
    fs::create_dir_all(parent)?;

    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(target_path)
        .map_err(|e| SyncError::Io(e.error))?;
    Ok(())
}

/// List backups for a profile's `hero_grid_config.json` (at most the single `.backup.json` file).
pub fn list_backups(grid_path: &Path) -> SyncResult<Vec<BackupEntry>> {
    let path = backup_path_for_grid(grid_path);
    if !path.is_file() {
        return Ok(Vec::new());
    }

    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Ok(Vec::new());
    };
    let meta = fs::metadata(&path)?;
    let created_at = meta.modified().ok().map(DateTime::<Utc>::from);
    Ok(vec![BackupEntry {
        filename: name.to_string(),
        path,
        is_initial: true,
        size_bytes: meta.len(),
        created_at,
    }])
}

/// Restore a specific backup (or the one-time `.backup.json` if `filename` is None) back to `grid_path`.
pub fn restore_backup(
    grid_path: &Path,
    profile_id: &str,
    filename: Option<&str>,
) -> SyncResult<BackupEntry> {
    let backups = list_backups(grid_path)?;
    let chosen = match filename {
        Some(name) => backups
            .into_iter()
            .find(|b| b.filename == name)
            .ok_or_else(|| SyncError::BackupNotFound(format!("{profile_id} ({name})")))?,
        None => backups
            .into_iter()
            .next()
            .ok_or_else(|| SyncError::BackupNotFound(profile_id.to_string()))?,
    };

    let meta = fs::symlink_metadata(&chosen.path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(SyncError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Refusing to restore backup from a symbolic link",
        )));
    }
    let bytes = fs::read(&chosen.path)?;
    atomic_write_bytes(grid_path, &bytes)?;
    Ok(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn creates_single_backup_in_same_folder_and_never_overwrites_it() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join("570/remote/cfg");
        let grid_path = cfg_dir.join("hero_grid_config.json");
        let expected_backup = cfg_dir.join("hero_grid_config.backup.json");
        let original = br#"{"version":3,"configs":[{"config_name":"Original","categories":[]}]}"#;
        atomic_write_bytes(&grid_path, original).unwrap();

        let bak = backup_existing_once(&grid_path, false).unwrap();
        assert_eq!(bak.as_deref(), Some(expected_backup.as_path()));
        assert_eq!(fs::read(&expected_backup).unwrap(), original);

        // Subsequent sync writes D2PT grids and must NOT overwrite or create another backup.
        let synced = br#"{"version":3,"configs":[{"config_name":"D2PT Synced","categories":[]}]}"#;
        atomic_write_bytes(&grid_path, synced).unwrap();
        assert!(backup_existing_once(&grid_path, false).unwrap().is_none());
        assert!(backup_existing_once(&grid_path, true).unwrap().is_none());
        assert_eq!(fs::read(&expected_backup).unwrap(), original);

        let entries = list_backups(&grid_path).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].filename, "hero_grid_config.backup.json");
        assert_eq!(entries[0].path, expected_backup);
        assert!(entries[0].is_initial);

        let restored = restore_backup(&grid_path, "12345", None).unwrap();
        assert_eq!(restored.filename, "hero_grid_config.backup.json");
        assert_eq!(fs::read(&grid_path).unwrap(), original);
        assert!(expected_backup.exists());
    }

    #[test]
    fn skips_backup_when_profile_was_already_synced() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join("570/remote/cfg");
        let grid_path = cfg_dir.join("hero_grid_config.json");
        let synced = br#"{"version":3,"configs":[{"config_name":"D2PT Synced","categories":[]}]}"#;
        atomic_write_bytes(&grid_path, synced).unwrap();

        assert!(backup_existing_once(&grid_path, true).unwrap().is_none());
        assert!(!cfg_dir.join("hero_grid_config.backup.json").exists());
    }
}
