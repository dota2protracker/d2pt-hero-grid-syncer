use chrono::{DateTime, Utc};
use d2pt_sync_core::{
    backup_existing_once, discover_profiles, grid_path_for_profile_checked, is_dota2_running,
    list_backups, load_presets, resolve_steam_root, resolve_sync_input, restore_backup,
    validate_steam3_id, validate_sync_url, AppConfig, AppPaths, BackupEntry, LogLevel, PresetEntry,
    SteamDiscovery, SyncEngine, SyncOptions, SyncReport, SyncSource, SyncState,
    MAX_SOURCE_LABEL_LEN, MAX_SYNC_SOURCES, MIN_AUTO_SYNC_INTERVAL_MINUTES,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_updater::UpdaterExt;
use url::Url;

/// Optional Ed25519 minisign public key injected by release CI (`D2PT_UPDATER_PUBKEY`).
const UPDATER_PUBKEY: Option<&str> = option_env!("D2PT_UPDATER_PUBKEY");

pub struct AppRuntime {
    pub paths: AppPaths,
    pub engine: Arc<SyncEngine>,
    pub config: Mutex<AppConfig>,
    pub state: Mutex<SyncState>,
    pub last_report: Mutex<Option<SyncReport>>,
    pub last_auto_sync_at: Mutex<Option<DateTime<Utc>>>,
    pub sync_in_progress: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BootstrapPayload {
    pub app_version: String,
    pub config: AppConfig,
    pub state: SyncState,
    pub presets: Vec<PresetEntry>,
    pub discovery: Option<SteamDiscovery>,
    pub discovery_error: Option<String>,
    pub dota_running: bool,
    pub last_report: Option<SyncReport>,
    pub updater_configured: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    pub channel: String,
    pub available: bool,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub notes: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddSourceInput {
    pub label: String,
    pub url: String,
    #[serde(default)]
    pub target_profiles: Vec<String>,
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

async fn execute_sync(
    app: &AppHandle,
    runtime: &AppRuntime,
    options: SyncOptions,
) -> Result<SyncReport, String> {
    if runtime
        .sync_in_progress
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("A sync is already in progress.".into());
    }

    let config_snapshot = runtime
        .config
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?
        .clone();
    let mut state_snapshot = runtime
        .state
        .lock()
        .map_err(|_| "State lock poisoned".to_string())?
        .clone();

    let result = runtime
        .engine
        .run_sync(&config_snapshot, &mut state_snapshot, options)
        .await;

    runtime.sync_in_progress.store(false, Ordering::SeqCst);

    match result {
        Ok(report) => {
            let _ = runtime.paths.save_state(&state_snapshot);
            if let Ok(mut guard) = runtime.state.lock() {
                *guard = state_snapshot;
            }
            if let Ok(mut guard) = runtime.last_report.lock() {
                *guard = Some(report.clone());
            }
            if let Ok(mut guard) = runtime.last_auto_sync_at.lock() {
                *guard = Some(Utc::now());
            }
            let _ = app.emit("sync-completed", &report);
            Ok(report)
        }
        Err(err) => {
            let msg = err.to_string();
            state_snapshot.push_log(LogLevel::Error, format!("Sync failed: {msg}"));
            let _ = runtime.paths.save_state(&state_snapshot);
            if let Ok(mut guard) = runtime.state.lock() {
                *guard = state_snapshot;
            }
            let _ = app.emit("sync-error", &msg);
            Err(msg)
        }
    }
}

#[tauri::command]
fn get_bootstrap_state(runtime: State<'_, Arc<AppRuntime>>) -> Result<BootstrapPayload, String> {
    let config = runtime
        .config
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?
        .clone();
    let state = runtime
        .state
        .lock()
        .map_err(|_| "State lock poisoned".to_string())?
        .clone();
    let last_report = runtime
        .last_report
        .lock()
        .map_err(|_| "Report lock poisoned".to_string())?
        .clone();

    let (discovery, discovery_error) =
        match resolve_steam_root(config.steam_root_override.as_deref())
            .and_then(|(root, auto)| discover_profiles(&root, auto))
        {
            Ok(d) => (Some(d), None),
            Err(e) => (None, Some(e.to_string())),
        };

    let presets = load_presets(Some(&runtime.paths.presets_file), config.allow_custom_hosts);

    Ok(BootstrapPayload {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        config,
        state,
        presets,
        discovery,
        discovery_error,
        dota_running: is_dota2_running(),
        last_report,
        updater_configured: UPDATER_PUBKEY
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false),
    })
}

#[tauri::command]
fn discover_steam(
    steam_root_override: Option<String>,
    runtime: State<'_, Arc<AppRuntime>>,
) -> Result<SteamDiscovery, String> {
    let override_path = steam_root_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    let (root, auto) = resolve_steam_root(override_path.as_deref()).map_err(|e| e.to_string())?;
    let discovery = discover_profiles(&root, auto).map_err(|e| e.to_string())?;

    // Persist override if changed
    if let Ok(mut cfg) = runtime.config.lock() {
        cfg.steam_root_override = if auto { None } else { Some(root) };
        let _ = runtime.paths.save_config(&cfg);
    }

    Ok(discovery)
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    mut next_config: AppConfig,
    runtime: State<'_, Arc<AppRuntime>>,
) -> Result<AppConfig, String> {
    if next_config.sources.len() > MAX_SYNC_SOURCES {
        return Err(format!(
            "Too many sync sources (maximum {MAX_SYNC_SOURCES})."
        ));
    }
    if next_config.sync_interval_minutes > 0
        && next_config.sync_interval_minutes < MIN_AUTO_SYNC_INTERVAL_MINUTES
    {
        next_config.sync_interval_minutes = MIN_AUTO_SYNC_INTERVAL_MINUTES;
    }

    for profile_id in &next_config.selected_profiles {
        validate_steam3_id(profile_id).map_err(|e| e.to_string())?;
    }

    // Validate all configured URLs, target profiles, and labels before persisting.
    for src in &mut next_config.sources {
        validate_sync_url(&src.url, next_config.allow_custom_hosts).map_err(|e| e.to_string())?;
        for pid in &src.target_profiles {
            validate_steam3_id(pid).map_err(|e| e.to_string())?;
        }
        src.label = sanitize_label(&src.label, &src.url)?;
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_autostart::ManagerExt;
        let autostart = app.autolaunch();
        if next_config.launch_on_startup {
            let _ = autostart.enable();
        } else {
            let _ = autostart.disable();
        }
    }

    runtime
        .paths
        .save_config(&next_config)
        .map_err(|e| e.to_string())?;
    if let Ok(mut guard) = runtime.config.lock() {
        *guard = next_config.clone();
    }
    Ok(next_config)
}

#[tauri::command]
fn add_source(
    input: AddSourceInput,
    runtime: State<'_, Arc<AppRuntime>>,
) -> Result<AppConfig, String> {
    let mut cfg = runtime
        .config
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?
        .clone();

    if cfg.sources.len() >= MAX_SYNC_SOURCES {
        return Err(format!(
            "Maximum of {MAX_SYNC_SOURCES} Sync URLs reached. Remove an existing one first."
        ));
    }

    for pid in &input.target_profiles {
        validate_steam3_id(pid).map_err(|e| e.to_string())?;
    }

    let resolved_url =
        resolve_sync_input(&input.url, cfg.allow_custom_hosts).map_err(|e| e.to_string())?;
    let normalized_url = resolved_url.to_string();

    if cfg.sources.iter().any(|s| s.url == normalized_url) {
        return Err("This Sync URL is already added.".into());
    }

    let label = sanitize_label(&input.label, &normalized_url)?;

    let mut source = SyncSource::new(label, normalized_url);
    source.target_profiles = input.target_profiles;
    cfg.sources.push(source);

    runtime.paths.save_config(&cfg).map_err(|e| e.to_string())?;
    if let Ok(mut guard) = runtime.config.lock() {
        *guard = cfg.clone();
    }
    Ok(cfg)
}

#[tauri::command]
fn remove_source(
    source_id: String,
    runtime: State<'_, Arc<AppRuntime>>,
) -> Result<AppConfig, String> {
    let mut cfg = runtime
        .config
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?
        .clone();
    cfg.sources.retain(|s| s.id != source_id);
    runtime.paths.save_config(&cfg).map_err(|e| e.to_string())?;
    if let Ok(mut guard) = runtime.config.lock() {
        *guard = cfg.clone();
    }
    Ok(cfg)
}

#[tauri::command]
async fn run_sync_now(
    app: AppHandle,
    force: bool,
    bypass_etag: bool,
    runtime: State<'_, Arc<AppRuntime>>,
) -> Result<SyncReport, String> {
    execute_sync(
        &app,
        &runtime,
        SyncOptions {
            force_write: force,
            bypass_etag,
            dota_running_override: None,
        },
    )
    .await
}

#[tauri::command]
fn list_profile_backups(
    steam3_id: String,
    runtime: State<'_, Arc<AppRuntime>>,
) -> Result<Vec<BackupEntry>, String> {
    let override_path = runtime
        .config
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?
        .steam_root_override
        .clone();
    let (root, _) = resolve_steam_root(override_path.as_deref()).map_err(|e| e.to_string())?;
    let grid_path = grid_path_for_profile_checked(&root, &steam3_id).map_err(|e| e.to_string())?;
    list_backups(&grid_path).map_err(|e| e.to_string())
}

#[tauri::command]
fn restore_profile_backup(
    steam3_id: String,
    filename: Option<String>,
    runtime: State<'_, Arc<AppRuntime>>,
) -> Result<BackupEntry, String> {
    let override_path = runtime
        .config
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?
        .steam_root_override
        .clone();
    let (root, _) = resolve_steam_root(override_path.as_deref()).map_err(|e| e.to_string())?;
    let grid_path = grid_path_for_profile_checked(&root, &steam3_id).map_err(|e| e.to_string())?;
    let restored =
        restore_backup(&grid_path, &steam3_id, filename.as_deref()).map_err(|e| e.to_string())?;

    if let Ok(mut state) = runtime.state.lock() {
        state.push_log(
            LogLevel::Info,
            format!(
                "Restored backup '{}' for profile {}",
                restored.filename, steam3_id
            ),
        );
        let _ = runtime.paths.save_state(&state);
    }

    Ok(restored)
}

#[tauri::command]
async fn check_for_updates(
    app: AppHandle,
    runtime: State<'_, Arc<AppRuntime>>,
) -> Result<UpdateCheckResult, String> {
    let channel = runtime
        .config
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?
        .update_channel;
    let current_version = env!("CARGO_PKG_VERSION").to_string();

    let Some(pubkey) = UPDATER_PUBKEY.map(str::trim).filter(|k| !k.is_empty()) else {
        return Ok(UpdateCheckResult {
            channel: channel.as_str().to_string(),
            available: false,
            current_version,
            latest_version: None,
            notes: None,
            message: "Auto-updater signing key is not embedded in this local dev build. Official GitHub Releases include signed updates.".into(),
        });
    };

    let endpoint = Url::parse(channel.manifest_url()).map_err(|e| e.to_string())?;
    let updater = app
        .updater_builder()
        .pubkey(pubkey)
        .endpoints(vec![endpoint])
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?;

    match updater.check().await.map_err(|e| e.to_string())? {
        Some(update) => Ok(UpdateCheckResult {
            channel: channel.as_str().to_string(),
            available: true,
            current_version,
            latest_version: Some(update.version.clone()),
            notes: update.body.clone(),
            message: format!(
                "Update v{} is available on the {} channel.",
                update.version,
                channel.as_str()
            ),
        }),
        None => Ok(UpdateCheckResult {
            channel: channel.as_str().to_string(),
            available: false,
            current_version: current_version.clone(),
            latest_version: Some(current_version),
            notes: None,
            message: format!("You are up to date on the {} channel.", channel.as_str()),
        }),
    }
}

#[tauri::command]
async fn install_update(app: AppHandle, runtime: State<'_, Arc<AppRuntime>>) -> Result<(), String> {
    let channel = runtime
        .config
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?
        .update_channel;
    let Some(pubkey) = UPDATER_PUBKEY.map(str::trim).filter(|k| !k.is_empty()) else {
        return Err("Auto-updater signing key is not embedded in this build.".into());
    };

    let endpoint = Url::parse(channel.manifest_url()).map_err(|e| e.to_string())?;
    let updater = app
        .updater_builder()
        .pubkey(pubkey)
        .endpoints(vec![endpoint])
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?;

    if let Some(update) = updater.check().await.map_err(|e| e.to_string())? {
        update
            .download_and_install(|_, _| {}, || {})
            .await
            .map_err(|e| e.to_string())?;
        app.restart();
    }
    Ok(())
}

fn sanitize_label(raw_label: &str, url: &str) -> Result<String, String> {
    let trimmed = raw_label.trim();
    if trimmed.is_empty() {
        return Ok(derive_label_from_url(url));
    }
    if trimmed.len() > MAX_SOURCE_LABEL_LEN {
        return Err(format!(
            "Label cannot exceed {MAX_SOURCE_LABEL_LEN} characters."
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Label cannot contain control characters.".into());
    }
    Ok(trimmed.to_string())
}

fn derive_label_from_url(url: &str) -> String {
    if let Ok(parsed) = Url::parse(url) {
        let path = parsed.path();
        if let Some(rest) = path.strip_prefix("/meta-hero-grids/sync/") {
            if !rest.starts_with("preset/") && rest.ends_with(".json") {
                return "D2PT Personal Grid".to_string();
            }
        }
        if let Some(seg) = parsed.path_segments().and_then(|mut s| s.next_back()) {
            let clean = seg.trim_end_matches(".json").replace(['-', '_'], " ");
            if !clean.is_empty() {
                return clean;
            }
        }
    }
    "D2PT Hero Grid".to_string()
}

fn backup_discovered_profiles_once(runtime: &AppRuntime) {
    let steam_override = runtime
        .config
        .lock()
        .ok()
        .and_then(|c| c.steam_root_override.clone());
    let Ok((root, auto)) = resolve_steam_root(steam_override.as_deref()) else {
        return;
    };
    let Ok(discovery) = discover_profiles(&root, auto) else {
        return;
    };

    if let Ok(mut state) = runtime.state.lock() {
        let mut created_any = false;
        for profile in &discovery.profiles {
            let already_synced = state
                .profiles
                .get(&profile.steam3_id)
                .map(|rt| rt.last_written_hash.is_some() || rt.last_synced_at.is_some())
                .unwrap_or(false);
            if let Ok(Some(path)) = backup_existing_once(&profile.grid_path, already_synced) {
                state.push_log(
                    LogLevel::Info,
                    format!(
                        "Profile {}: saved one-time backup to {}",
                        profile.steam3_id,
                        path.display()
                    ),
                );
                created_any = true;
            }
        }
        if created_any {
            let _ = runtime.paths.save_state(&state);
        }
    }
}

fn spawn_background_scheduler(app: AppHandle, runtime: Arc<AppRuntime>) {
    tauri::async_runtime::spawn(async move {
        // Initial delay so UI finishes mounting before first background poll.
        tokio::time::sleep(Duration::from_secs(5)).await;
        let mut was_dota_running = is_dota2_running();

        loop {
            let dota_now = is_dota2_running();
            let (interval_mins, has_targets, has_pending_deferred) = {
                let cfg = runtime.config.lock().ok();
                let st = runtime.state.lock().ok();
                let interval = cfg
                    .as_ref()
                    .map(|c| {
                        if c.sync_interval_minutes > 0 {
                            c.sync_interval_minutes.max(MIN_AUTO_SYNC_INTERVAL_MINUTES)
                        } else {
                            0
                        }
                    })
                    .unwrap_or(0);
                let targets = cfg
                    .as_ref()
                    .map(|c| !c.selected_profiles.is_empty() && c.sources.iter().any(|s| s.enabled))
                    .unwrap_or(false);
                let pending = st
                    .as_ref()
                    .map(|s| s.profiles.values().any(|p| p.pending_while_dota_running))
                    .unwrap_or(false);
                (interval, targets, pending)
            };

            let dota_just_closed = was_dota_running && !dota_now;
            was_dota_running = dota_now;

            if has_targets && has_pending_deferred && !dota_now {
                if dota_just_closed {
                    // Let Steam Cloud settle for a few seconds after Dota 2 exits.
                    tokio::time::sleep(Duration::from_secs(6)).await;
                }
                let _ = execute_sync(&app, &runtime, SyncOptions::default()).await;
            } else if has_targets && interval_mins > 0 {
                let due = runtime
                    .last_auto_sync_at
                    .lock()
                    .ok()
                    .and_then(|g| *g)
                    .map(|last| (Utc::now() - last).num_seconds() >= (interval_mins as i64) * 60)
                    .unwrap_or(true);
                if due {
                    let _ = execute_sync(&app, &runtime, SyncOptions::default()).await;
                }
            }

            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let paths = AppPaths::default_paths();
    let config = paths.load_config().unwrap_or_default();
    let state = paths.load_state().unwrap_or_default();
    let engine = Arc::new(SyncEngine::new().expect("Failed to build HTTP sync engine"));

    let runtime = Arc::new(AppRuntime {
        paths,
        engine,
        config: Mutex::new(config),
        state: Mutex::new(state),
        last_report: Mutex::new(None),
        last_auto_sync_at: Mutex::new(None),
        sync_in_progress: AtomicBool::new(false),
    });

    let mut builder = tauri::Builder::default()
        .manage(runtime.clone())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                None,
            ))
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
                show_main_window(app);
            }));
    }

    builder
        .setup(move |app| {
            // System Tray setup
            let open_item =
                MenuItem::with_id(app, "open", "Open D2PT Hero Grid Sync", true, None::<&str>)?;
            let sync_item = MenuItem::with_id(app, "sync_now", "Sync Now", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &sync_item, &sep, &quit_item])?;

            let tray_runtime = runtime.clone();
            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .tooltip("D2PT Hero Grid Sync")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "open" => show_main_window(app),
                    "sync_now" => {
                        let app_handle = app.clone();
                        let rt = tray_runtime.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = execute_sync(&app_handle, &rt, SyncOptions::default()).await;
                        });
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            backup_discovered_profiles_once(&runtime);
            spawn_background_scheduler(app.handle().clone(), runtime.clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Minimize to system tray on window close so background syncing keeps running.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let _ = window.hide();
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap_state,
            discover_steam,
            save_config,
            add_source,
            remove_source,
            run_sync_now,
            list_profile_backups,
            restore_profile_backup,
            check_for_updates,
            install_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running D2PT Hero Grid Sync");
}
