use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    extract::Extension,
    http::{Request, Response},
};
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::{
    api::cursor::proxy::{self, CursorProxy},
    network::NetworkClients,
    Result,
};

pub const LATEST_MANIFEST_URL: &str =
    "https://github.com/tlkppm/ModelBridge/releases/latest/download/latest.json";
pub const PORTABLE_MANIFEST_URL: &str =
    "https://github.com/tlkppm/ModelBridge/releases/latest/download/portable-latest.json";
pub const RELEASES_PAGE_URL: &str = "https://github.com/tlkppm/ModelBridge/releases/latest";

const SUCCESS_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const FAILURE_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableAppUpdate {
    pub current_version: String,
    pub latest_version: String,
    pub notes: Option<String>,
    pub release_url: String,
}

struct CachedCheck {
    checked_at: Instant,
    succeeded: bool,
    update: Option<AvailableAppUpdate>,
}

#[derive(Clone)]
pub struct AppUpdateService {
    app_version: String,
    clients: NetworkClients,
    cache: Arc<Mutex<Option<CachedCheck>>>,
}

#[derive(Deserialize)]
struct UpdateManifest {
    version: Option<String>,
    notes: Option<String>,
}

impl AppUpdateService {
    pub fn new(app_version: impl Into<String>, clients: NetworkClients) -> Self {
        Self {
            app_version: normalized_version(&app_version.into()),
            clients,
            cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn current_version(&self) -> &str {
        &self.app_version
    }

    pub async fn cached_or_check(&self) -> Option<AvailableAppUpdate> {
        {
            let guard = self.cache.lock().await;
            if let Some(cached) = guard.as_ref() {
                let ttl = if cached.succeeded {
                    SUCCESS_CACHE_TTL
                } else {
                    FAILURE_CACHE_TTL
                };
                if cached.checked_at.elapsed() < ttl {
                    return cached.update.clone();
                }
            }
        }
        self.refresh().await
    }

    pub async fn force_check(&self) -> Option<AvailableAppUpdate> {
        self.refresh().await
    }

    async fn refresh(&self) -> Option<AvailableAppUpdate> {
        let result = self.fetch_latest().await;
        let (succeeded, update) = match result {
            Ok(update) => (true, update),
            Err(error) => {
                tracing::debug!(%error, "PrismGate update manifest check failed");
                (false, None)
            }
        };
        let mut guard = self.cache.lock().await;
        *guard = Some(CachedCheck {
            checked_at: Instant::now(),
            succeeded,
            update: update.clone(),
        });
        update
    }

    async fn fetch_latest(&self) -> std::result::Result<Option<AvailableAppUpdate>, String> {
        let client = self
            .clients
            .default_client()
            .await
            .map_err(|error| error.to_string())?;
        let urls = [LATEST_MANIFEST_URL, PORTABLE_MANIFEST_URL];
        let mut last_error = String::new();
        for url in urls {
            match client.get(url).timeout(CHECK_TIMEOUT).send().await {
                Ok(response) if response.status().is_success() => {
                    let manifest = response
                        .json::<UpdateManifest>()
                        .await
                        .map_err(|error| error.to_string())?;
                    return Ok(evaluate_manifest(&self.app_version, manifest));
                }
                Ok(response) => {
                    last_error = format!("{url} returned {}", response.status());
                }
                Err(error) => {
                    last_error = error.to_string();
                }
            }
        }
        Err(last_error)
    }
}

pub async fn check_cursor_updates(
    Extension(proxy): Extension<CursorProxy>,
    Extension(updater): Extension<AppUpdateService>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let updater_bg = updater.clone();
    tokio::spawn(async move {
        if let Some(update) = updater_bg.force_check().await {
            tracing::info!(
                current = %update.current_version,
                latest = %update.latest_version,
                "PrismGate update discovered during Grok Build update check"
            );
        }
    });
    let upstream = proxy::forward_buffered(&proxy, request).await?;
    Ok(upstream.into_response())
}

fn evaluate_manifest(
    current_version: &str,
    manifest: UpdateManifest,
) -> Option<AvailableAppUpdate> {
    let latest = normalized_version(manifest.version.as_deref()?);
    if !is_newer_version(current_version, &latest) {
        return None;
    }
    let notes = manifest
        .notes
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    Some(AvailableAppUpdate {
        current_version: normalized_version(current_version),
        latest_version: latest,
        notes,
        release_url: RELEASES_PAGE_URL.to_owned(),
    })
}

pub fn normalized_version(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        env!("CARGO_PKG_VERSION").to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let cur = parse_semver(current);
    let cand = parse_semver(candidate);
    match (cur, cand) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    let (core, is_stable) = match cleaned.split_once('-') {
        Some((head, _)) => (head, false),
        None => (cleaned, true),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, is_stable))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_accurately() {
        assert!(is_newer_version("1.0.22", "1.0.23"));
        assert!(is_newer_version("v1.0.22", "v1.1.0"));
        assert!(is_newer_version("1.0.22-rc.1", "1.0.22"));
        assert!(!is_newer_version("1.0.22", "1.0.22"));
        assert!(!is_newer_version("1.0.23", "1.0.22"));
        assert!(!is_newer_version("1.0.22", "1.0.22-beta.1"));
    }

    #[test]
    fn evaluates_update_manifest_only_when_newer() {
        let newer = evaluate_manifest(
            "1.0.22",
            UpdateManifest {
                version: Some("v1.0.23".into()),
                notes: Some("PrismGate v1.0.23".into()),
            },
        )
        .unwrap();
        assert_eq!(newer.latest_version, "1.0.23");
        assert_eq!(newer.notes.as_deref(), Some("PrismGate v1.0.23"));

        let same = evaluate_manifest(
            "1.0.22",
            UpdateManifest {
                version: Some("1.0.22".into()),
                notes: None,
            },
        );
        assert!(same.is_none());
    }
}
