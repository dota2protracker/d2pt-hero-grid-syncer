use crate::error::{SyncError, SyncResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const DOTA_GRID_VERSION: u32 = 3;
pub const MAX_GRID_PAYLOAD_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const MAX_CONFIGS_PER_FILE: usize = 64;
pub const MAX_CATEGORIES_PER_CONFIG: usize = 128;
pub const MAX_HEROES_PER_CATEGORY: usize = 512;
pub const MAX_NAME_LEN: usize = 160;
pub const MAX_COORD_ABS: f64 = 10_000.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HeroGridFile {
    pub version: u32,
    pub configs: Vec<HeroGridConfig>,
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HeroGridConfig {
    pub config_name: String,
    pub categories: Vec<HeroGridCategory>,
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HeroGridCategory {
    pub category_name: String,
    pub x_position: f64,
    pub y_position: f64,
    pub width: f64,
    pub height: f64,
    pub hero_ids: Vec<u32>,
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

impl HeroGridFile {
    pub fn empty() -> Self {
        Self {
            version: DOTA_GRID_VERSION,
            configs: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Parse raw JSON bytes and validate strictly as a Valve v3 hero_grid_config.json payload.
    pub fn parse_and_validate_remote(bytes: &[u8]) -> SyncResult<Self> {
        if bytes.len() > MAX_GRID_PAYLOAD_BYTES {
            return Err(SyncError::PayloadTooLarge {
                max_bytes: MAX_GRID_PAYLOAD_BYTES,
            });
        }

        let mut grid: HeroGridFile = serde_json::from_slice(bytes)
            .map_err(|e| SyncError::InvalidGrid(format!("Malformed JSON: {e}")))?;

        grid.validate_remote()?;
        Ok(grid)
    }

    /// Parse an existing local Steam `hero_grid_config.json`.
    /// More lenient than remote validation (allows empty `configs`), so user edits aren't rejected.
    pub fn parse_local(bytes: &[u8]) -> SyncResult<Self> {
        let grid: HeroGridFile = serde_json::from_slice(bytes)
            .map_err(|e| SyncError::InvalidGrid(format!("Malformed local JSON: {e}")))?;
        if grid.version != DOTA_GRID_VERSION {
            return Err(SyncError::InvalidGrid(format!(
                "Unsupported local grid version {} (expected {})",
                grid.version, DOTA_GRID_VERSION
            )));
        }
        Ok(grid)
    }

    /// Strict validation for remote Sync URL payloads before they ever touch disk.
    pub fn validate_remote(&mut self) -> SyncResult<()> {
        if self.version != DOTA_GRID_VERSION {
            return Err(SyncError::InvalidGrid(format!(
                "Unsupported version {} (expected {})",
                self.version, DOTA_GRID_VERSION
            )));
        }

        if self.configs.is_empty() {
            return Err(SyncError::InvalidGrid(
                "Sync payload has an empty 'configs' array".into(),
            ));
        }

        if self.configs.len() > MAX_CONFIGS_PER_FILE {
            return Err(SyncError::InvalidGrid(format!(
                "Too many configs ({}, max {})",
                self.configs.len(),
                MAX_CONFIGS_PER_FILE
            )));
        }

        // Strip unexpected extra fields on remote payloads so only pure Valve v3 data is written.
        self.extra.clear();

        for (ci, cfg) in self.configs.iter_mut().enumerate() {
            let trimmed = cfg.config_name.trim().to_string();
            if trimmed.is_empty() {
                return Err(SyncError::InvalidGrid(format!(
                    "configs[{ci}] has an empty config_name"
                )));
            }
            if trimmed.len() > MAX_NAME_LEN {
                return Err(SyncError::InvalidGrid(format!(
                    "configs[{ci}] config_name exceeds {MAX_NAME_LEN} chars"
                )));
            }
            if trimmed.chars().any(|c| c.is_control()) {
                return Err(SyncError::InvalidGrid(format!(
                    "configs[{ci}] config_name contains control characters"
                )));
            }
            cfg.config_name = trimmed;
            cfg.extra.clear();

            if cfg.categories.len() > MAX_CATEGORIES_PER_CONFIG {
                return Err(SyncError::InvalidGrid(format!(
                    "configs[{ci}] has too many categories ({}, max {})",
                    cfg.categories.len(),
                    MAX_CATEGORIES_PER_CONFIG
                )));
            }

            for (ki, cat) in cfg.categories.iter_mut().enumerate() {
                if cat.category_name.len() > MAX_NAME_LEN {
                    return Err(SyncError::InvalidGrid(format!(
                        "configs[{ci}].categories[{ki}] category_name exceeds {MAX_NAME_LEN} chars"
                    )));
                }
                if cat.category_name.chars().any(|c| c.is_control()) {
                    return Err(SyncError::InvalidGrid(format!(
                        "configs[{ci}].categories[{ki}] category_name contains control characters"
                    )));
                }
                if !is_valid_coord(cat.x_position)
                    || !is_valid_coord(cat.y_position)
                    || !is_valid_dimension(cat.width)
                    || !is_valid_dimension(cat.height)
                {
                    return Err(SyncError::InvalidGrid(format!(
                        "configs[{ci}].categories[{ki}] has invalid geometry ({}, {}, {}x{})",
                        cat.x_position, cat.y_position, cat.width, cat.height
                    )));
                }
                if cat.hero_ids.len() > MAX_HEROES_PER_CATEGORY {
                    return Err(SyncError::InvalidGrid(format!(
                        "configs[{ci}].categories[{ki}] has too many hero_ids ({}, max {})",
                        cat.hero_ids.len(),
                        MAX_HEROES_PER_CATEGORY
                    )));
                }
                if cat.hero_ids.iter().any(|&id| id == 0 || id > 10_000) {
                    return Err(SyncError::InvalidGrid(format!(
                        "configs[{ci}].categories[{ki}] contains out-of-range hero_id"
                    )));
                }
                cat.extra.clear();
            }
        }

        Ok(())
    }

    pub fn to_pretty_json(&self) -> SyncResult<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn config_names(&self) -> Vec<String> {
        self.configs.iter().map(|c| c.config_name.clone()).collect()
    }
}

fn is_valid_coord(v: f64) -> bool {
    v.is_finite() && v.abs() <= MAX_COORD_ABS
}

fn is_valid_dimension(v: f64) -> bool {
    v.is_finite() && v > 0.0 && v <= MAX_COORD_ABS
}

pub fn normalize_tab_key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_valid_valve_v3_grid() {
        let raw = r#"{
            "version": 3,
            "configs": [
                {
                    "config_name": "D2PT Classic 7.42",
                    "categories": [
                        {
                            "category_name": "Carry",
                            "x_position": 0,
                            "y_position": 0,
                            "width": 380,
                            "height": 260,
                            "hero_ids": [1, 44, 93]
                        }
                    ]
                }
            ]
        }"#;
        let parsed = HeroGridFile::parse_and_validate_remote(raw.as_bytes()).unwrap();
        assert_eq!(parsed.version, 3);
        assert_eq!(parsed.configs.len(), 1);
        assert_eq!(parsed.configs[0].config_name, "D2PT Classic 7.42");
    }

    #[test]
    fn rejects_wrong_version_or_zero_hero_id() {
        let bad_ver = r#"{"version": 2, "configs": [{"config_name": "X", "categories": []}]}"#;
        assert!(HeroGridFile::parse_and_validate_remote(bad_ver.as_bytes()).is_err());

        let bad_hero = r#"{
            "version": 3,
            "configs": [{
                "config_name": "X",
                "categories": [{
                    "category_name": "C",
                    "x_position": 0, "y_position": 0, "width": 100, "height": 100,
                    "hero_ids": [0]
                }]
            }]
        }"#;
        assert!(HeroGridFile::parse_and_validate_remote(bad_hero.as_bytes()).is_err());
    }
}
