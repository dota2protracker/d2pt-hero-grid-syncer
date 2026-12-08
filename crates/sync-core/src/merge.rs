use crate::config::SyncMode;
use crate::grid::{normalize_tab_key, HeroGridConfig, HeroGridFile};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub struct MergeOutcome {
    pub grid: HeroGridFile,
    pub managed_config_names: Vec<String>,
    pub changed: bool,
    pub added_tabs: Vec<String>,
    pub updated_tabs: Vec<String>,
    pub removed_tabs: Vec<String>,
    pub preserved_user_tabs: usize,
}

/// Merge incoming synced configs into an existing local `hero_grid_config.json`.
///
/// - In `SyncMode::ManagedMerge`:
///   - Tabs previously owned by synced sources (`previously_managed_names`) that are no longer
///     present in `incoming_configs` are cleanly removed.
///   - Tabs present in `incoming_configs` update matching existing tabs in-place (case-insensitive
///     by `config_name`), or append if new.
///   - Unmanaged user-created tabs are preserved untouched in their original order.
/// - In `SyncMode::ReplaceAll`:
///   - Replaces the entire `configs` list with `incoming_configs`.
pub fn merge_hero_grids(
    existing: Option<&HeroGridFile>,
    previously_managed_names: &[String],
    incoming_configs: &[HeroGridConfig],
    mode: SyncMode,
) -> MergeOutcome {
    // Deduplicate incoming configs by normalized name (last source wins if two sources share a tab name).
    let mut deduped_incoming: Vec<HeroGridConfig> = Vec::new();
    let mut incoming_pos: HashMap<String, usize> = HashMap::new();
    for cfg in incoming_configs {
        let key = normalize_tab_key(&cfg.config_name);
        if let Some(&idx) = incoming_pos.get(&key) {
            deduped_incoming[idx] = cfg.clone();
        } else {
            incoming_pos.insert(key, deduped_incoming.len());
            deduped_incoming.push(cfg.clone());
        }
    }

    let managed_config_names: Vec<String> = deduped_incoming
        .iter()
        .map(|c| c.config_name.clone())
        .collect();

    let incoming_by_key: HashMap<String, &HeroGridConfig> = deduped_incoming
        .iter()
        .map(|c| (normalize_tab_key(&c.config_name), c))
        .collect();

    let prev_managed_keys: HashSet<String> = previously_managed_names
        .iter()
        .map(|n| normalize_tab_key(n))
        .collect();

    let base = existing.cloned().unwrap_or_else(HeroGridFile::empty);

    if mode == SyncMode::ReplaceAll {
        let prev_keys: HashSet<String> = base
            .configs
            .iter()
            .map(|c| normalize_tab_key(&c.config_name))
            .collect();

        let mut added_tabs = Vec::new();
        let mut updated_tabs = Vec::new();
        for cfg in &deduped_incoming {
            let key = normalize_tab_key(&cfg.config_name);
            if prev_keys.contains(&key) {
                updated_tabs.push(cfg.config_name.clone());
            } else {
                added_tabs.push(cfg.config_name.clone());
            }
        }
        let removed_tabs: Vec<String> = base
            .configs
            .iter()
            .filter(|c| !incoming_by_key.contains_key(&normalize_tab_key(&c.config_name)))
            .map(|c| c.config_name.clone())
            .collect();

        let next_grid = HeroGridFile {
            version: crate::grid::DOTA_GRID_VERSION,
            configs: deduped_incoming,
            extra: base.extra.clone(),
        };
        let changed = existing.map(|e| e != &next_grid).unwrap_or(true);
        return MergeOutcome {
            grid: next_grid,
            managed_config_names,
            changed,
            added_tabs,
            updated_tabs,
            removed_tabs,
            preserved_user_tabs: 0,
        };
    }

    // ManagedMerge mode
    let mut next_configs: Vec<HeroGridConfig> = Vec::new();
    let mut seen_incoming_keys: HashSet<String> = HashSet::new();
    let mut added_tabs = Vec::new();
    let mut updated_tabs = Vec::new();
    let mut removed_tabs = Vec::new();
    let mut preserved_user_tabs = 0usize;

    for existing_cfg in &base.configs {
        let key = normalize_tab_key(&existing_cfg.config_name);
        if let Some(incoming_cfg) = incoming_by_key.get(&key) {
            // Update managed tab in-place
            if existing_cfg != *incoming_cfg {
                updated_tabs.push(incoming_cfg.config_name.clone());
            }
            next_configs.push((*incoming_cfg).clone());
            seen_incoming_keys.insert(key);
        } else if prev_managed_keys.contains(&key) {
            // Previously managed by D2PT sync, no longer in incoming sources -> remove cleanly
            removed_tabs.push(existing_cfg.config_name.clone());
        } else {
            // User's own local custom grid -> preserve untouched
            next_configs.push(existing_cfg.clone());
            preserved_user_tabs += 1;
        }
    }

    // Append new incoming tabs in source order
    for incoming_cfg in &deduped_incoming {
        let key = normalize_tab_key(&incoming_cfg.config_name);
        if !seen_incoming_keys.contains(&key) {
            added_tabs.push(incoming_cfg.config_name.clone());
            next_configs.push(incoming_cfg.clone());
            seen_incoming_keys.insert(key);
        }
    }

    let next_grid = HeroGridFile {
        version: crate::grid::DOTA_GRID_VERSION,
        configs: next_configs,
        extra: base.extra.clone(),
    };
    let changed = existing.map(|e| e != &next_grid).unwrap_or(true);

    MergeOutcome {
        grid: next_grid,
        managed_config_names,
        changed,
        added_tabs,
        updated_tabs,
        removed_tabs,
        preserved_user_tabs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::HeroGridCategory;
    use std::collections::BTreeMap;

    fn make_config(name: &str, heroes: Vec<u32>) -> HeroGridConfig {
        HeroGridConfig {
            config_name: name.to_string(),
            categories: vec![HeroGridCategory {
                category_name: "Core".to_string(),
                x_position: 0.0,
                y_position: 0.0,
                width: 300.0,
                height: 200.0,
                hero_ids: heroes,
                extra: BTreeMap::new(),
            }],
            extra: BTreeMap::new(),
        }
    }

    #[test]
    fn managed_merge_preserves_user_tabs_and_updates_synced_tabs() {
        let existing = HeroGridFile {
            version: 3,
            configs: vec![
                make_config("My Personal Fun Grid", vec![14, 15]),
                make_config("D2PT Meta 7.41", vec![1, 2]),
                make_config("D2PT Classic", vec![10, 20]),
            ],
            extra: BTreeMap::new(),
        };

        let prev_managed = vec!["D2PT Meta 7.41".to_string(), "D2PT Classic".to_string()];
        let incoming = vec![
            make_config("D2PT Classic", vec![10, 20, 30]),
            make_config("D2PT Meta 7.42", vec![44, 93]),
        ];

        let outcome = merge_hero_grids(
            Some(&existing),
            &prev_managed,
            &incoming,
            SyncMode::ManagedMerge,
        );

        assert!(outcome.changed);
        assert_eq!(outcome.preserved_user_tabs, 1);
        assert_eq!(outcome.removed_tabs, vec!["D2PT Meta 7.41"]);
        assert_eq!(outcome.updated_tabs, vec!["D2PT Classic"]);
        assert_eq!(outcome.added_tabs, vec!["D2PT Meta 7.42"]);
        let names: Vec<String> = outcome
            .grid
            .configs
            .iter()
            .map(|c| c.config_name.clone())
            .collect();
        assert_eq!(
            names,
            vec!["My Personal Fun Grid", "D2PT Classic", "D2PT Meta 7.42"]
        );
    }

    #[test]
    fn identical_merge_reports_unchanged() {
        let existing = HeroGridFile {
            version: 3,
            configs: vec![make_config("D2PT Classic", vec![1, 2, 3])],
            extra: BTreeMap::new(),
        };
        let outcome = merge_hero_grids(
            Some(&existing),
            &["D2PT Classic".to_string()],
            &[make_config("D2PT Classic", vec![1, 2, 3])],
            SyncMode::ManagedMerge,
        );
        assert!(!outcome.changed);
        assert!(outcome.added_tabs.is_empty());
        assert!(outcome.updated_tabs.is_empty());
        assert!(outcome.removed_tabs.is_empty());
    }

    #[test]
    fn replace_all_overwrites_user_tabs() {
        let existing = HeroGridFile {
            version: 3,
            configs: vec![make_config("User Tab", vec![1])],
            extra: BTreeMap::new(),
        };
        let outcome = merge_hero_grids(
            Some(&existing),
            &[],
            &[make_config("D2PT Only", vec![2])],
            SyncMode::ReplaceAll,
        );
        assert!(outcome.changed);
        assert_eq!(outcome.preserved_user_tabs, 0);
        assert_eq!(outcome.grid.configs.len(), 1);
        assert_eq!(outcome.grid.configs[0].config_name, "D2PT Only");
    }
}
