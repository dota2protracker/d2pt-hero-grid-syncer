use crate::backup::list_backups;
use crate::error::{SyncError, SyncResult};
use crate::grid::HeroGridFile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const STEAM_ID64_BASE: u64 = 76561197960265728;
pub const DOTA2_APP_ID: &str = "570";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamProfile {
    /// Steam3 account ID (directory name under `Steam/userdata/<steam3_id>`).
    pub steam3_id: String,
    /// Steam64 ID if convertible.
    pub steam64_id: Option<String>,
    /// Display name from `config/loginusers.vdf`, if available.
    pub persona_name: Option<String>,
    /// Login username from `config/loginusers.vdf`, if available.
    pub account_name: Option<String>,
    /// True if `loginusers.vdf` marks this account as `MostRecent = 1`.
    pub most_recent: bool,
    /// Unix timestamp of last login from `loginusers.vdf`.
    pub last_login_ts: Option<u64>,
    /// Full path to `<Steam>/userdata/<steam3_id>/570/remote/cfg/hero_grid_config.json`.
    pub grid_path: PathBuf,
    /// True if the `570` (Dota 2) folder exists under this profile.
    pub has_dota_dir: bool,
    /// True if `hero_grid_config.json` currently exists on disk.
    pub has_grid_file: bool,
    /// Names of hero grid tabs currently present on disk (if readable).
    pub existing_config_names: Vec<String>,
    /// Number of D2PT backups available for this profile.
    pub backup_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamDiscovery {
    pub steam_root: PathBuf,
    pub detected_automatically: bool,
    pub profiles: Vec<SteamProfile>,
}

/// Detect the local Steam root directory across Windows, macOS, and Linux.
pub fn detect_steam_root() -> Option<PathBuf> {
    candidate_steam_roots()
        .into_iter()
        .find(|candidate| is_valid_steam_root(candidate))
}

pub fn is_valid_steam_root(path: &Path) -> bool {
    path.is_dir() && path.join("userdata").is_dir()
}

pub fn resolve_steam_root(override_path: Option<&Path>) -> SyncResult<(PathBuf, bool)> {
    if let Some(custom) = override_path {
        if is_valid_steam_root(custom) {
            return Ok((custom.to_path_buf(), false));
        }
        // Also tolerate the user picking `<Steam>/userdata` directly.
        if custom.file_name().and_then(|n| n.to_str()) == Some("userdata") {
            if let Some(parent) = custom.parent() {
                if is_valid_steam_root(parent) {
                    return Ok((parent.to_path_buf(), false));
                }
            }
        }
        return Err(SyncError::SteamNotFound);
    }

    detect_steam_root()
        .map(|p| (p, true))
        .ok_or(SyncError::SteamNotFound)
}

/// Strictly validate a Steam3 profile ID so it can never be used for path traversal.
pub fn validate_steam3_id(steam3_id: &str) -> SyncResult<&str> {
    if steam3_id.is_empty()
        || steam3_id.len() > 20
        || !steam3_id.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(SyncError::InvalidProfileId(steam3_id.to_string()));
    }
    let num: u64 = steam3_id
        .parse()
        .map_err(|_| SyncError::InvalidProfileId(steam3_id.to_string()))?;
    if num == 0 {
        return Err(SyncError::InvalidProfileId(steam3_id.to_string()));
    }
    Ok(steam3_id)
}

pub fn grid_path_for_profile_checked(steam_root: &Path, steam3_id: &str) -> SyncResult<PathBuf> {
    let valid = validate_steam3_id(steam3_id)?;
    Ok(grid_path_for_profile(steam_root, valid))
}

pub fn grid_path_for_profile(steam_root: &Path, steam3_id: &str) -> PathBuf {
    steam_root
        .join("userdata")
        .join(steam3_id)
        .join(DOTA2_APP_ID)
        .join("remote")
        .join("cfg")
        .join("hero_grid_config.json")
}

/// Discover Steam profiles under `steam_root/userdata`, enriched with `config/loginusers.vdf`.
pub fn discover_profiles(
    steam_root: &Path,
    detected_automatically: bool,
) -> SyncResult<SteamDiscovery> {
    let userdata_dir = steam_root.join("userdata");
    if !userdata_dir.is_dir() {
        return Err(SyncError::SteamNotFound);
    }

    let login_users = parse_loginusers_file(&steam_root.join("config").join("loginusers.vdf"))
        .unwrap_or_default();

    let mut profiles = Vec::new();
    for entry in fs::read_dir(&userdata_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // Steam userdata folders are positive numeric Steam3 IDs (skip "0", "ac", "anonymous", etc.)
        let Ok(steam3_num) = name.parse::<u64>() else {
            continue;
        };
        if steam3_num == 0 {
            continue;
        }

        let steam3_id = steam3_num.to_string();
        let steam64_id = Some((STEAM_ID64_BASE + steam3_num).to_string());
        let user_meta = login_users.get(&steam3_id);

        let dota_dir = path.join(DOTA2_APP_ID);
        let grid_path = grid_path_for_profile(steam_root, &steam3_id);
        let has_dota_dir = dota_dir.is_dir();
        let has_grid_file = grid_path.is_file();

        let existing_config_names = if has_grid_file {
            fs::read(&grid_path)
                .ok()
                .and_then(|b| HeroGridFile::parse_local(&b).ok())
                .map(|g| g.config_names())
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let backup_count = list_backups(&grid_path).map(|b| b.len()).unwrap_or(0);

        profiles.push(SteamProfile {
            steam3_id,
            steam64_id,
            persona_name: user_meta.and_then(|m| m.persona_name.clone()),
            account_name: user_meta.and_then(|m| m.account_name.clone()),
            most_recent: user_meta.map(|m| m.most_recent).unwrap_or(false),
            last_login_ts: user_meta.and_then(|m| m.timestamp),
            grid_path,
            has_dota_dir,
            has_grid_file,
            existing_config_names,
            backup_count,
        });
    }

    // Sort: MostRecent first, then has_dota_dir, then latest login timestamp, then steam3_id.
    profiles.sort_by(|a, b| {
        b.most_recent
            .cmp(&a.most_recent)
            .then_with(|| b.has_dota_dir.cmp(&a.has_dota_dir))
            .then_with(|| b.last_login_ts.cmp(&a.last_login_ts))
            .then_with(|| a.steam3_id.cmp(&b.steam3_id))
    });

    Ok(SteamDiscovery {
        steam_root: steam_root.to_path_buf(),
        detected_automatically,
        profiles,
    })
}

#[derive(Debug, Clone, Default)]
pub struct LoginUserMeta {
    pub persona_name: Option<String>,
    pub account_name: Option<String>,
    pub most_recent: bool,
    pub timestamp: Option<u64>,
}

/// Parse Valve's `config/loginusers.vdf` into a map keyed by `steam3_id`.
pub fn parse_loginusers_file(path: &Path) -> Option<HashMap<String, LoginUserMeta>> {
    let content = fs::read_to_string(path).ok()?;
    Some(parse_loginusers_vdf(&content))
}

pub fn parse_loginusers_vdf(content: &str) -> HashMap<String, LoginUserMeta> {
    let tokens = tokenize_vdf(content);
    let mut idx = 0;
    let root = parse_vdf_object(&tokens, &mut idx);
    let mut out = HashMap::new();

    // Find top-level "users" object (case-insensitive)
    let users_obj = root.into_iter().find_map(|(k, v)| {
        if k.eq_ignore_ascii_case("users") {
            match v {
                VdfValue::Object(map) => Some(map),
                VdfValue::String(_) => None,
            }
        } else {
            None
        }
    });

    let Some(users) = users_obj else {
        return out;
    };

    for (steam64_str, val) in users {
        let VdfValue::Object(fields) = val else {
            continue;
        };
        let Ok(steam64) = steam64_str.parse::<u64>() else {
            continue;
        };
        if steam64 <= STEAM_ID64_BASE {
            continue;
        }
        let steam3 = (steam64 - STEAM_ID64_BASE).to_string();

        let mut meta = LoginUserMeta::default();
        for (fk, fv) in fields {
            let VdfValue::String(s) = fv else { continue };
            if fk.eq_ignore_ascii_case("PersonaName") {
                meta.persona_name = Some(s);
            } else if fk.eq_ignore_ascii_case("AccountName") {
                meta.account_name = Some(s);
            } else if fk.eq_ignore_ascii_case("MostRecent") {
                meta.most_recent = s.trim() == "1";
            } else if fk.eq_ignore_ascii_case("Timestamp") {
                meta.timestamp = s.trim().parse::<u64>().ok();
            }
        }
        out.insert(steam3, meta);
    }

    out
}

#[derive(Debug)]
enum VdfToken {
    Str(String),
    LBrace,
    RBrace,
}

#[derive(Debug)]
enum VdfValue {
    String(String),
    Object(Vec<(String, VdfValue)>),
}

fn tokenize_vdf(input: &str) -> Vec<VdfToken> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let n = chars.len();

    while i < n {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // Line comment //
        if c == '/' && i + 1 < n && chars[i + 1] == '/' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '{' {
            tokens.push(VdfToken::LBrace);
            i += 1;
            continue;
        }
        if c == '}' {
            tokens.push(VdfToken::RBrace);
            i += 1;
            continue;
        }
        if c == '"' {
            i += 1;
            let mut buf = String::new();
            while i < n && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < n {
                    let next = chars[i + 1];
                    match next {
                        '"' => buf.push('"'),
                        '\\' => buf.push('\\'),
                        'n' => buf.push('\n'),
                        't' => buf.push('\t'),
                        other => buf.push(other),
                    }
                    i += 2;
                } else {
                    buf.push(chars[i]);
                    i += 1;
                }
            }
            if i < n && chars[i] == '"' {
                i += 1;
            }
            tokens.push(VdfToken::Str(buf));
            continue;
        }
        // Unquoted bareword token
        let mut buf = String::new();
        while i < n
            && !chars[i].is_whitespace()
            && chars[i] != '{'
            && chars[i] != '}'
            && chars[i] != '"'
        {
            buf.push(chars[i]);
            i += 1;
        }
        if !buf.is_empty() {
            tokens.push(VdfToken::Str(buf));
        }
    }

    tokens
}

fn parse_vdf_object(tokens: &[VdfToken], idx: &mut usize) -> Vec<(String, VdfValue)> {
    let mut pairs = Vec::new();
    while *idx < tokens.len() {
        match &tokens[*idx] {
            VdfToken::RBrace => {
                *idx += 1;
                break;
            }
            VdfToken::Str(key) => {
                let key = key.clone();
                *idx += 1;
                if *idx >= tokens.len() {
                    break;
                }
                match &tokens[*idx] {
                    VdfToken::Str(val) => {
                        pairs.push((key, VdfValue::String(val.clone())));
                        *idx += 1;
                    }
                    VdfToken::LBrace => {
                        *idx += 1;
                        let nested = parse_vdf_object(tokens, idx);
                        pairs.push((key, VdfValue::Object(nested)));
                    }
                    VdfToken::RBrace => {
                        // Unexpected closing brace; stop this block cleanly
                        break;
                    }
                }
            }
            VdfToken::LBrace => {
                *idx += 1;
                let _ = parse_vdf_object(tokens, idx);
            }
        }
    }
    pairs
}

fn candidate_steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();

    #[cfg(target_os = "windows")]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        use winreg::RegKey;

        if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam") {
            if let Ok(path) = hkcu.get_value::<String, _>("SteamPath") {
                roots.push(PathBuf::from(path));
            }
        }
        if let Ok(hklm) =
            RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SOFTWARE\\WOW6432Node\\Valve\\Steam")
        {
            if let Ok(path) = hklm.get_value::<String, _>("InstallPath") {
                roots.push(PathBuf::from(path));
            }
        }
        if let Ok(hklm) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SOFTWARE\\Valve\\Steam") {
            if let Ok(path) = hklm.get_value::<String, _>("InstallPath") {
                roots.push(PathBuf::from(path));
            }
        }
        roots.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
        roots.push(PathBuf::from(r"C:\Program Files\Steam"));
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()) {
            roots.push(home.join("Library/Application Support/Steam"));
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(home) = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()) {
            roots.push(home.join(".local/share/Steam"));
            roots.push(home.join(".steam/steam"));
            roots.push(home.join(".steam/root"));
            roots.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
            roots.push(home.join("snap/steam/common/.local/share/Steam"));
        }
    }

    roots
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn parses_valve_loginusers_vdf() {
        let sample = r#"
// Steam login users
"users"
{
    "76561198003147605"
    {
        "AccountName"       "d2pt_main"
        "PersonaName"       "D2PT \"Boss\""
        "MostRecent"        "1"
        "Timestamp"         "1733600000"
    }
    "76561198100000000"
    {
        "AccountName"       "smurf_acc"
        "PersonaName"       "Support Only"
        "MostRecent"        "0"
        "Timestamp"         "1733000000"
    }
}
"#;
        let parsed = parse_loginusers_vdf(sample);
        assert_eq!(parsed.len(), 2);

        let main = parsed.get("42881877").expect("steam3 conversion");
        assert_eq!(main.persona_name.as_deref(), Some("D2PT \"Boss\""));
        assert_eq!(main.account_name.as_deref(), Some("d2pt_main"));
        assert!(main.most_recent);
        assert_eq!(main.timestamp, Some(1733600000));
    }

    #[test]
    fn discovers_profiles_and_sorts_most_recent_first() {
        let dir = TempDir::new().unwrap();
        let steam = dir.path();
        fs::create_dir_all(steam.join("config")).unwrap();
        fs::create_dir_all(steam.join("userdata/42881877/570/remote/cfg")).unwrap();
        fs::create_dir_all(steam.join("userdata/139734272/570/remote/cfg")).unwrap();
        fs::create_dir_all(steam.join("userdata/0")).unwrap();

        fs::write(
            steam.join("config/loginusers.vdf"),
            r#""users" {
                "76561198003147605" { "PersonaName" "MainAcc" "MostRecent" "1" "Timestamp" "200" }
                "76561198100000000" { "PersonaName" "AltAcc" "MostRecent" "0" "Timestamp" "100" }
            }"#,
        )
        .unwrap();

        let discovery = discover_profiles(steam, false).unwrap();
        assert_eq!(discovery.profiles.len(), 2);
        assert_eq!(discovery.profiles[0].steam3_id, "42881877");
        assert_eq!(
            discovery.profiles[0].persona_name.as_deref(),
            Some("MainAcc")
        );
        assert_eq!(discovery.profiles[1].steam3_id, "139734272");
    }

    #[test]
    fn rejects_path_traversal_in_steam3_id() {
        assert!(validate_steam3_id("42881877").is_ok());
        assert!(validate_steam3_id("").is_err());
        assert!(validate_steam3_id("0").is_err());
        assert!(validate_steam3_id("../config").is_err());
        assert!(validate_steam3_id("42881877/../../evil").is_err());
        assert!(validate_steam3_id(r"C:\Windows\System32").is_err());
    }
}
