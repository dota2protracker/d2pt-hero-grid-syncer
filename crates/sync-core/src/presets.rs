use crate::error::{SyncError, SyncResult};
use crate::http::validate_sync_url;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

pub const PRESETS_CONFIG_VERSION: u32 = 1;
pub const MAX_PRESETS_FILE_BYTES: u64 = 256 * 1024; // 256 KiB
pub const MAX_PRESETS: usize = 64;
pub const MAX_PRESET_LABEL_LEN: usize = 80;
pub const MAX_PRESET_DESC_LEN: usize = 200;

/// Built-in default presets bundled from the repository-root `presets.json`.
pub const DEFAULT_PRESETS_JSON: &str = include_str!("../../../presets.json");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PresetEntry {
    pub slug: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetsConfigFile {
    pub version: u32,
    pub presets: Vec<PresetEntry>,
}

/// Parse and strictly validate a `presets.json` payload against the same host/scheme
/// security rules as Sync URLs.
pub fn parse_and_validate_presets(
    raw_json: &str,
    allow_custom_hosts: bool,
) -> SyncResult<Vec<PresetEntry>> {
    let parsed: PresetsConfigFile = serde_json::from_str(raw_json)?;
    if parsed.version != PRESETS_CONFIG_VERSION {
        return Err(SyncError::InvalidConfig(format!(
            "Unsupported presets.json version {} (expected {PRESETS_CONFIG_VERSION})",
            parsed.version
        )));
    }
    if parsed.presets.len() > MAX_PRESETS {
        return Err(SyncError::InvalidConfig(format!(
            "Too many presets ({}, max {MAX_PRESETS})",
            parsed.presets.len()
        )));
    }

    let mut seen_slugs = HashSet::new();
    let mut validated = Vec::with_capacity(parsed.presets.len());

    for preset in parsed.presets {
        let slug = preset.slug.trim().to_string();
        if slug.is_empty()
            || slug.len() > 64
            || !slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Err(SyncError::InvalidConfig(format!(
                "Invalid preset slug '{slug}'"
            )));
        }
        if !seen_slugs.insert(slug.clone()) {
            return Err(SyncError::InvalidConfig(format!(
                "Duplicate preset slug '{slug}'"
            )));
        }

        let label = preset.label.trim().to_string();
        if label.is_empty()
            || label.len() > MAX_PRESET_LABEL_LEN
            || label.chars().any(|c| c.is_control())
        {
            return Err(SyncError::InvalidConfig(format!(
                "Invalid preset label for '{slug}'"
            )));
        }

        let description = preset.description.trim().to_string();
        if description.len() > MAX_PRESET_DESC_LEN || description.chars().any(|c| c.is_control()) {
            return Err(SyncError::InvalidConfig(format!(
                "Invalid preset description for '{slug}'"
            )));
        }

        let normalized_url = validate_sync_url(&preset.url, allow_custom_hosts)?.to_string();
        validated.push(PresetEntry {
            slug,
            label,
            description,
            url: normalized_url,
        });
    }

    Ok(validated)
}

/// Return the validated built-in presets embedded from `presets.json`.
pub fn builtin_presets() -> Vec<PresetEntry> {
    parse_and_validate_presets(DEFAULT_PRESETS_JSON, false)
        .expect("Built-in presets.json must always be valid")
}

/// Load presets from an optional override file (e.g. `<config_dir>/presets.json`),
/// falling back to the built-in `presets.json` if the override does not exist or fails validation.
pub fn load_presets(override_path: Option<&Path>, allow_custom_hosts: bool) -> Vec<PresetEntry> {
    if let Some(path) = override_path {
        if let Ok(meta) = fs::symlink_metadata(path) {
            if meta.is_file()
                && !meta.file_type().is_symlink()
                && meta.len() <= MAX_PRESETS_FILE_BYTES
            {
                if let Ok(raw) = fs::read_to_string(path) {
                    if let Ok(entries) = parse_and_validate_presets(&raw, allow_custom_hosts) {
                        if !entries.is_empty() {
                            return entries;
                        }
                    }
                }
            }
        }
    }
    builtin_presets()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn builtin_presets_parse_and_match_canonical_namespace() {
        let presets = builtin_presets();
        assert_eq!(presets.len(), 3);
        assert_eq!(presets[0].slug, "d2pt-classic");
        assert_eq!(
            presets[0].url,
            "https://dota2protracker.com/meta-hero-grids/sync/preset/d2pt-classic.json"
        );
        assert_eq!(presets[1].slug, "role-tier-list");
        assert_eq!(presets[2].slug, "pro-meta");
    }

    #[test]
    fn rejects_malicious_host_or_http_in_presets_override() {
        let evil = r#"{
            "version": 1,
            "presets": [
                {
                    "slug": "evil",
                    "label": "Evil Grid",
                    "url": "https://evil.example.com/grid.json"
                }
            ]
        }"#;
        assert!(parse_and_validate_presets(evil, false).is_err());

        let dir = TempDir::new().unwrap();
        let override_file = dir.path().join("presets.json");
        fs::write(&override_file, evil).unwrap();

        // Falls back safely to built-in presets when override violates security rules.
        let loaded = load_presets(Some(&override_file), false);
        assert_eq!(loaded, builtin_presets());
    }
}
