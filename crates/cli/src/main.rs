use clap::{Parser, Subcommand, ValueEnum};
use d2pt_sync_core::{
    discover_profiles, grid_path_for_profile_checked, list_backups, resolve_steam_root,
    resolve_sync_input, restore_backup, validate_steam3_id, AppConfig, AppPaths, HeroGridFile,
    SyncEngine, SyncMode, SyncOptions, SyncSource,
};
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(
    name = "d2pt-grid-sync",
    version,
    about = "Dota2ProTracker Hero Grid Sync CLI"
)]
struct Cli {
    /// Custom directory for config.json and state.json (defaults to OS app config/data dirs)
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    /// Override Steam installation directory
    #[arg(long, global = true)]
    steam_dir: Option<PathBuf>,

    /// Output structured JSON instead of human-readable text
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliSyncMode {
    ManagedMerge,
    ReplaceAll,
}

impl From<CliSyncMode> for SyncMode {
    fn from(value: CliSyncMode) -> Self {
        match value {
            CliSyncMode::ManagedMerge => SyncMode::ManagedMerge,
            CliSyncMode::ReplaceAll => SyncMode::ReplaceAll,
        }
    }
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Discover local Steam installation and profiles
    Discover,

    /// Run a one-shot sync using either saved config or explicit --url and --profile flags
    Sync {
        /// One or more Sync URLs (if omitted, uses saved config sources)
        #[arg(long = "url")]
        urls: Vec<String>,

        /// One or more Steam3 profile IDs (if omitted, uses saved config selected_profiles)
        #[arg(long = "profile")]
        profiles: Vec<String>,

        /// Merge strategy
        #[arg(long, value_enum)]
        mode: Option<CliSyncMode>,

        /// Write even if Dota 2 is running
        #[arg(long)]
        force: bool,

        /// Bypass ETag cache and re-download payloads
        #[arg(long)]
        bypass_etag: bool,

        /// Allow non-dota2protracker.com hosts (and localhost HTTP)
        #[arg(long)]
        allow_custom_hosts: bool,
    },

    /// List or restore backups for a Steam profile
    Backup {
        /// Steam3 profile ID
        #[arg(long)]
        profile: String,

        /// Restore the latest backup (or specify a filename with --file)
        #[arg(long)]
        restore: bool,

        /// Specific backup filename to restore
        #[arg(long)]
        file: Option<String>,
    },

    /// Strictly validate a local hero_grid_config.json file against the Valve v3 contract
    Validate {
        /// Path to hero_grid_config.json
        path: PathBuf,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let paths = match &cli.data_dir {
        Some(dir) => AppPaths::in_dir(dir),
        None => AppPaths::default_paths(),
    };

    match cli.command {
        Commands::Discover => {
            let (steam_root, auto) = resolve_steam_root(cli.steam_dir.as_deref())?;
            let discovery = discover_profiles(&steam_root, auto)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&discovery)?);
            } else {
                println!(
                    "Steam root: {} ({})",
                    discovery.steam_root.display(),
                    if discovery.detected_automatically {
                        "auto-detected"
                    } else {
                        "manual"
                    }
                );
                if discovery.profiles.is_empty() {
                    println!("No Steam profiles found under userdata/.");
                }
                for p in &discovery.profiles {
                    let display = p.persona_name.as_deref().unwrap_or("<unknown>");
                    let recent = if p.most_recent { " [most recent]" } else { "" };
                    println!(
                        "  - {} ({}) {} | dota_dir={} | grid_tabs={} | backups={}",
                        display,
                        p.steam3_id,
                        recent,
                        p.has_dota_dir,
                        p.existing_config_names.len(),
                        p.backup_count
                    );
                }
            }
        }
        Commands::Sync {
            urls,
            profiles,
            mode,
            force,
            bypass_etag,
            allow_custom_hosts,
        } => {
            let mut config = paths.load_config().unwrap_or_else(|_| AppConfig::default());
            if let Some(steam_dir) = cli.steam_dir {
                config.steam_root_override = Some(steam_dir);
            }
            if allow_custom_hosts {
                config.allow_custom_hosts = true;
            }
            if !urls.is_empty() {
                let mut resolved_sources = Vec::with_capacity(urls.len());
                for (i, raw) in urls.into_iter().enumerate() {
                    let resolved = resolve_sync_input(&raw, config.allow_custom_hosts)?;
                    resolved_sources.push(SyncSource::new(
                        format!("CLI Source {}", i + 1),
                        resolved.to_string(),
                    ));
                }
                config.sources = resolved_sources;
            }
            if !profiles.is_empty() {
                for p in &profiles {
                    validate_steam3_id(p)?;
                }
                config.selected_profiles = profiles;
            }
            if let Some(m) = mode {
                config.sync_mode = m.into();
            }

            let mut state = paths.load_state().unwrap_or_default();
            let engine = SyncEngine::new()?;
            let report = engine
                .run_sync(
                    &config,
                    &mut state,
                    SyncOptions {
                        force_write: force,
                        bypass_etag,
                        dota_running_override: None,
                    },
                )
                .await?;
            paths.save_state(&state)?;

            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Sync completed (dota_running={}, deferred={})",
                    report.dota_running, report.deferred_due_to_dota
                );
                for s in &report.sources {
                    println!(
                        "  source '{}' -> {:?} (configs={}, patch={})",
                        s.label,
                        s.status,
                        s.config_count,
                        s.patch.as_deref().unwrap_or("-")
                    );
                    if let Some(err) = &s.error {
                        println!("    error: {err}");
                    }
                }
                for p in &report.profiles {
                    println!(
                        "  profile {} -> {:?} (+{} ~{} -{}, preserved={})",
                        p.steam3_id,
                        p.status,
                        p.added_tabs.len(),
                        p.updated_tabs.len(),
                        p.removed_tabs.len(),
                        p.preserved_user_tabs
                    );
                    if let Some(err) = &p.error {
                        println!("    error: {err}");
                    }
                }
            }
        }
        Commands::Backup {
            profile,
            restore,
            file,
        } => {
            let (steam_root, _) = resolve_steam_root(cli.steam_dir.as_deref())?;
            let grid_path = grid_path_for_profile_checked(&steam_root, &profile)?;
            if restore {
                let entry = restore_backup(&grid_path, &profile, file.as_deref())?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&entry)?);
                } else {
                    println!("Restored {} -> {}", entry.filename, grid_path.display());
                }
            } else {
                let entries = list_backups(&grid_path)?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&entries)?);
                } else if entries.is_empty() {
                    println!("No backups found for profile {profile}.");
                } else {
                    for b in entries {
                        println!(
                            "  - {} ({} bytes){}",
                            b.filename,
                            b.size_bytes,
                            if b.is_initial { " [initial]" } else { "" }
                        );
                    }
                }
            }
        }
        Commands::Validate { path } => {
            let bytes = fs::read(&path)?;
            let grid = HeroGridFile::parse_and_validate_remote(&bytes)?;
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "valid": true,
                        "version": grid.version,
                        "config_count": grid.configs.len(),
                        "config_names": grid.config_names(),
                    }))?
                );
            } else {
                println!(
                    "Valid Valve v{} hero grid ({} configs: {})",
                    grid.version,
                    grid.configs.len(),
                    grid.config_names().join(", ")
                );
            }
        }
    }

    Ok(())
}
