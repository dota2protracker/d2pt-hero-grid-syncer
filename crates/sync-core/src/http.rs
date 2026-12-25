use crate::error::{SyncError, SyncResult};
use crate::grid::{HeroGridFile, MAX_GRID_PAYLOAD_BYTES};
use futures_util::StreamExt;
use std::time::Duration;
use url::Url;
use wreq::header::{ETAG, IF_NONE_MATCH, LOCATION};
use wreq::{Client, StatusCode};
use wreq_util::Emulation;

pub const DEFAULT_ALLOWED_HOSTS: &[&str] = &["dota2protracker.com", "www.dota2protracker.com"];
pub const CANONICAL_SYNC_BASE: &str = "https://dota2protracker.com/meta-hero-grids/sync";
pub const MAX_URL_LEN: usize = 2048;
pub const MAX_REDIRECTS: usize = 5;
const MIN_TOKEN_LEN: usize = 20;
const MAX_TOKEN_LEN: usize = 32;

#[derive(Debug, Clone)]
pub struct RemoteGridMetadata {
    pub etag: Option<String>,
    pub patch: Option<String>,
    pub source_name: Option<String>,
    pub schema_version: Option<String>,
}

#[derive(Debug, Clone)]
pub enum FetchOutcome {
    NotModified,
    Updated {
        grid: HeroGridFile,
        meta: RemoteGridMetadata,
    },
}

/// Returns true if `s` matches the canonical personal sync token format (`^[A-Za-z0-9_-]{20,32}$`).
pub fn is_valid_personal_token(s: &str) -> bool {
    (MIN_TOKEN_LEN..=MAX_TOKEN_LEN).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Resolve user input that may be either:
/// - a raw personal sync token (`^[A-Za-z0-9_-]{20,32}$`),
/// - a Hero Grid Studio share URL (`https://dota2protracker.com/meta-hero-grids?grid=<token>`), or
/// - a full Sync URL.
///
/// The resulting URL is always validated by [`validate_sync_url`].
pub fn resolve_sync_input(raw_input: &str, allow_custom_hosts: bool) -> SyncResult<Url> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() {
        return Err(SyncError::InvalidUrl("URL or token cannot be empty".into()));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(SyncError::InvalidUrl(
            "URL or token cannot contain control characters".into(),
        ));
    }

    // 1) Bare personal sync token -> canonical personal sync URL
    if !trimmed.contains("://") && !trimmed.contains('/') && is_valid_personal_token(trimmed) {
        let candidate = format!("{CANONICAL_SYNC_BASE}/{trimmed}.json");
        return validate_sync_url(&candidate, allow_custom_hosts);
    }

    // 2) Full URL (also normalizing D2PT Studio share links `?grid=<token>`)
    let parsed = validate_sync_url(trimmed, allow_custom_hosts)?;
    if let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) {
        let is_d2pt_main = DEFAULT_ALLOWED_HOSTS.iter().any(|&h| h == host);
        let path = parsed.path().trim_end_matches('/');
        if is_d2pt_main && path == "/meta-hero-grids" {
            if let Some((_, token)) = parsed
                .query_pairs()
                .find(|(k, v)| k == "grid" && is_valid_personal_token(v))
            {
                let candidate = format!("{CANONICAL_SYNC_BASE}/{token}.json");
                return validate_sync_url(&candidate, allow_custom_hosts);
            }
        }
    }

    Ok(parsed)
}

/// Redact personal capability tokens from Sync URLs before writing them to logs or error messages.
pub fn redact_sync_url(url: &Url) -> String {
    let path = url.path();
    if let Some(rest) = path.strip_prefix("/meta-hero-grids/sync/") {
        if !rest.starts_with("preset/") && rest.ends_with(".json") {
            let mut sanitized = url.clone();
            sanitized.set_path("/meta-hero-grids/sync/REDACTED.json");
            sanitized.set_query(None);
            sanitized.set_fragment(None);
            return sanitized.to_string();
        }
    }
    url.to_string()
}

/// Validate a Sync URL against scheme, credentials, length, and host allowlist rules.
pub fn validate_sync_url(raw_url: &str, allow_custom_hosts: bool) -> SyncResult<Url> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(SyncError::InvalidUrl("URL cannot be empty".into()));
    }
    if trimmed.len() > MAX_URL_LEN {
        return Err(SyncError::InvalidUrl(format!(
            "URL exceeds maximum length of {MAX_URL_LEN} characters"
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(SyncError::InvalidUrl(
            "URL cannot contain control characters".into(),
        ));
    }

    let parsed = Url::parse(trimmed)
        .map_err(|e| SyncError::InvalidUrl(format!("Could not parse URL: {e}")))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(SyncError::InvalidUrl(
            "Embedded credentials in Sync URLs are not allowed".into(),
        ));
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| SyncError::InvalidUrl("URL must include a hostname".into()))?
        .to_ascii_lowercase();

    let is_loopback = host == "127.0.0.1" || host == "localhost" || host == "::1";
    let scheme = parsed.scheme();

    match scheme {
        "https" => {}
        "http" if allow_custom_hosts && is_loopback => {}
        "http" => {
            return Err(SyncError::InvalidUrl(
                "Only HTTPS sync URLs are allowed (HTTP is permitted only for localhost when custom hosts are enabled)".into(),
            ));
        }
        other => {
            return Err(SyncError::InvalidUrl(format!(
                "Unsupported URL scheme '{other}' (expected https)"
            )));
        }
    }

    if !allow_custom_hosts {
        let allowed = DEFAULT_ALLOWED_HOSTS.iter().any(|&h| h == host)
            || host.ends_with(".dota2protracker.com");
        if !allowed {
            return Err(SyncError::DisallowedHost { host });
        }
    }

    Ok(parsed)
}

pub fn build_http_client() -> SyncResult<Client> {
    Ok(Client::builder()
        // Use a browser protocol profile rather than a custom User-Agent alone.
        // Cloudflare can evaluate TLS and HTTP/2 fingerprints before request headers.
        .emulation(Emulation::Chrome147)
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10))
        // Redirects are handled manually in `fetch_sync_url` so every hop is re-validated
        // against the scheme and host allowlist.
        .redirect(wreq::redirect::Policy::none())
        .build()?)
}

/// Fetch and strictly validate a Valve v3 hero grid from a Sync URL, using `If-None-Match` when available.
pub async fn fetch_sync_url(
    client: &Client,
    raw_url: &str,
    etag: Option<&str>,
    allow_custom_hosts: bool,
) -> SyncResult<FetchOutcome> {
    let mut current_url = validate_sync_url(raw_url, allow_custom_hosts)?;
    let sanitized_etag = etag
        .map(str::trim)
        .filter(|t| !t.is_empty() && t.len() <= 256 && !t.chars().any(|c| c.is_control()));

    let mut resp = None;
    for hop in 0..=MAX_REDIRECTS {
        let mut req = client.get(current_url.as_str());
        if let Some(tag) = sanitized_etag {
            req = req.header(IF_NONE_MATCH, tag);
        }

        let response = req.send().await?;
        if matches!(
            response.status(),
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        ) {
            if hop == MAX_REDIRECTS {
                return Err(SyncError::InvalidUrl(format!(
                    "Exceeded maximum redirect limit ({MAX_REDIRECTS})"
                )));
            }
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    SyncError::InvalidUrl("Redirect response missing valid Location header".into())
                })?;
            let next_url = current_url.join(location).map_err(|e| {
                SyncError::InvalidUrl(format!("Invalid redirect Location header: {e}"))
            })?;
            // Re-validate every redirect hop against scheme & host allowlist to prevent SSRF / host bypass.
            current_url = validate_sync_url(next_url.as_str(), allow_custom_hosts)?;
            continue;
        }

        resp = Some(response);
        break;
    }

    let resp = resp.ok_or_else(|| SyncError::InvalidUrl("No HTTP response received".into()))?;

    if resp.status() == StatusCode::NOT_MODIFIED {
        return Ok(FetchOutcome::NotModified);
    }

    if !resp.status().is_success() {
        return Err(SyncError::HttpStatus {
            status: resp.status().as_u16(),
            url: redact_sync_url(&current_url),
        });
    }

    if let Some(len) = resp.content_length() {
        if len as usize > MAX_GRID_PAYLOAD_BYTES {
            return Err(SyncError::PayloadTooLarge {
                max_bytes: MAX_GRID_PAYLOAD_BYTES,
            });
        }
    }

    let meta = RemoteGridMetadata {
        etag: header_string(&resp, ETAG.as_str()),
        patch: header_string(&resp, "x-d2pt-patch"),
        source_name: header_string(&resp, "x-d2pt-source-name"),
        schema_version: header_string(&resp, "x-d2pt-schema"),
    };

    let mut buf: Vec<u8> = Vec::new();
    let mut chunks = resp.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk?;
        if buf.len().saturating_add(chunk.len()) > MAX_GRID_PAYLOAD_BYTES {
            return Err(SyncError::PayloadTooLarge {
                max_bytes: MAX_GRID_PAYLOAD_BYTES,
            });
        }
        buf.extend_from_slice(&chunk);
    }

    let grid = HeroGridFile::parse_and_validate_remote(&buf)?;
    Ok(FetchOutcome::Updated { grid, meta })
}

fn header_string(resp: &wreq::Response, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(|c| c.is_control()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_https_and_default_host_allowlist() {
        assert!(validate_sync_url(
            "https://dota2protracker.com/meta-hero-grids/sync/preset/d2pt-classic.json",
            false
        )
        .is_ok());
        assert!(validate_sync_url(
            "https://devpreview.dota2protracker.com/meta-hero-grids/sync/abc.json",
            false
        )
        .is_ok());
        assert!(validate_sync_url("http://dota2protracker.com/grid.json", false).is_err());
        assert!(validate_sync_url("https://evil.example.com/grid.json", false).is_err());
        assert!(validate_sync_url("https://selfhosted.example.com/grid.json", true).is_ok());
        assert!(validate_sync_url(
            "http://127.0.0.1:5173/meta-hero-grids/sync/preset/d2pt-classic.json",
            true
        )
        .is_ok());
        assert!(validate_sync_url(
            "http://127.0.0.1:5173/meta-hero-grids/sync/preset/d2pt-classic.json",
            false
        )
        .is_err());
        // Reject credentials and control characters
        assert!(validate_sync_url(
            "https://dota2protracker.com@evil.example.com/grid.json",
            false
        )
        .is_err());
        assert!(validate_sync_url(
            "https://user:pass@dota2protracker.com/meta-hero-grids/sync/preset/d2pt-classic.json",
            false
        )
        .is_err());
        assert!(validate_sync_url(
            "https://dota2protracker.com/meta-hero-grids/sync/preset/d2pt-classic.json\r\nX-Injected: 1",
            false
        )
        .is_err());
    }

    #[test]
    fn resolves_personal_tokens_studio_links_and_full_urls() {
        let token = "AbCdEf0123456789_-XyZwVu"; // 24 chars
        let resolved = resolve_sync_input(token, false).unwrap();
        assert_eq!(
            resolved.as_str(),
            "https://dota2protracker.com/meta-hero-grids/sync/AbCdEf0123456789_-XyZwVu.json"
        );

        let share_url = format!("https://dota2protracker.com/meta-hero-grids?grid={token}");
        let resolved_share = resolve_sync_input(&share_url, false).unwrap();
        assert_eq!(resolved_share, resolved);

        // Too-short or invalid tokens are rejected
        assert!(resolve_sync_input("short_tok", false).is_err());
        assert!(resolve_sync_input("../etc/passwd1234567890", false).is_err());
    }

    #[test]
    fn redacts_personal_tokens_but_keeps_public_preset_urls() {
        let personal = Url::parse(
            "https://dota2protracker.com/meta-hero-grids/sync/AbCdEf0123456789_-XyZwVu.json",
        )
        .unwrap();
        assert_eq!(
            redact_sync_url(&personal),
            "https://dota2protracker.com/meta-hero-grids/sync/REDACTED.json"
        );

        let preset =
            Url::parse("https://dota2protracker.com/meta-hero-grids/sync/preset/d2pt-classic.json")
                .unwrap();
        assert_eq!(redact_sync_url(&preset), preset.as_str());
    }
}
