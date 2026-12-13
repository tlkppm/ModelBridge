use std::{
    collections::HashMap,
    fs,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, HeaderValue, Response, StatusCode},
    Json,
};
use serde::Serialize;

use crate::{
    config::managed_data_dir,
    cursor::services::{
        plan_usage::{self, ModelUsageBreakdownItem},
        provider_quotas::ProviderQuotaBar,
    },
    local_app::{cpamc, magpie},
    model::OfficialPricingStatus,
    Result,
};

const LOGO_MISS_TTL: Duration = Duration::from_secs(3600);
const LOGO_FETCH_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_LOGO_BYTES: usize = 256 * 1024;

static LOGO_MISS_CACHE: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

use super::ControlService;

#[derive(Clone, Debug, Serialize)]
pub struct BridgePlanUsageResponse {
    pub console_url: String,
    pub pricing_source: String,
    pub pricing_synced_at_ms: Option<i64>,
    pub pricing_model_count: usize,
    pub quota_bars: Vec<ProviderQuotaBar>,
    pub model_usage: Vec<ModelUsageBreakdownItem>,
    pub total_calls: i64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct BridgeUpdateState {
    pub available: bool,
    pub checked: bool,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BridgeAboutResponse {
    pub app_name: &'static str,
    pub version: String,
    pub console_url: String,
    pub proxy_url: Option<String>,
    pub runtime_mode: &'static str,
    pub enabled_models: usize,
    pub gateways: Vec<String>,
    pub update: BridgeUpdateState,
    pub copy_block: String,
}

pub(super) async fn plan_usage(
    State(service): State<ControlService>,
) -> Result<Json<BridgePlanUsageResponse>> {
    let quota_report = service.quotas().report().await;
    let pricing_status = service.pricing_catalog().status();
    let breakdown =
        plan_usage::collect_model_usage_breakdown(service.store(), service.pricing_catalog())
            .await?;
    let console_url = resolve_console_url(&service).await;

    Ok(Json(BridgePlanUsageResponse {
        console_url,
        pricing_source: pricing_status.source,
        pricing_synced_at_ms: pricing_status.synced_at_ms,
        pricing_model_count: pricing_status.model_count,
        quota_bars: quota_report.bars,
        model_usage: breakdown.models,
        total_calls: breakdown.total_calls,
        total_tokens: breakdown.total_tokens,
        total_cost_usd: breakdown.total_cost_usd,
    }))
}

pub(super) async fn about(
    State(service): State<ControlService>,
) -> Result<Json<BridgeAboutResponse>> {
    let update = service.updater().cached_or_check().await;
    let payload = build_about_payload(&service, update, false).await?;
    Ok(Json(payload))
}

pub(super) async fn check_updates(
    State(service): State<ControlService>,
) -> Result<Json<BridgeAboutResponse>> {
    let update = service.updater().force_check().await;
    let payload = build_about_payload(&service, update, true).await?;
    Ok(Json(payload))
}

pub(super) async fn pricing_catalog_status(
    State(service): State<ControlService>,
) -> Result<Json<OfficialPricingStatus>> {
    Ok(Json(service.pricing_catalog().status()))
}

pub(super) async fn sync_official_pricing(
    State(service): State<ControlService>,
) -> Result<Json<OfficialPricingStatus>> {
    let status = service.pricing_catalog().sync_now().await?;
    Ok(Json(status))
}

pub(super) async fn online_logo(
    State(service): State<ControlService>,
    Path(raw_slug): Path<String>,
) -> Response<Body> {
    let Some(slug) = sanitize_logo_slug(&raw_slug) else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .expect("empty 404 response");
    };

    if let Some(cached) = read_cached_logo(&slug) {
        return svg_response(cached);
    }

    if is_recent_logo_miss(&slug) {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .expect("empty 404 response");
    }

    let Ok(client) = service.clients().default_client().await else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .expect("empty 404 response");
    };

    let candidates = [
        format!(
            "https://cdn.jsdelivr.net/npm/@lobehub/icons-static-svg@latest/icons/{slug}-color.svg"
        ),
        format!("https://unpkg.com/@lobehub/icons-static-svg@latest/icons/{slug}-color.svg"),
        format!("https://models.dev/logos/{slug}.svg"),
        format!("https://cdn.jsdelivr.net/npm/@lobehub/icons-static-svg@latest/icons/{slug}.svg"),
    ];

    for url in candidates {
        let Ok(resp) = client
            .get(&url)
            .timeout(LOGO_FETCH_TIMEOUT)
            .header(reqwest::header::USER_AGENT, "PrismGate/1.0")
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(bytes) = resp.bytes().await else {
            continue;
        };
        if is_valid_svg(&bytes) {
            let payload = bytes.to_vec();
            write_cached_logo(&slug, &payload);
            return svg_response(payload);
        }
    }

    mark_logo_miss(&slug);
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .body(Body::empty())
        .expect("empty 404 response")
}

fn sanitize_logo_slug(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches(".svg").to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 48 {
        return None;
    }
    if !trimmed
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
    {
        return None;
    }
    Some(trimmed)
}

fn is_valid_svg(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_LOGO_BYTES {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    (trimmed.starts_with("<svg") || trimmed.starts_with("<?xml")) && trimmed.contains("<svg")
}

fn logo_cache_path(slug: &str) -> Option<std::path::PathBuf> {
    managed_data_dir()
        .ok()
        .map(|dir| dir.join("logos").join(format!("{slug}.svg")))
}

fn read_cached_logo(slug: &str) -> Option<Vec<u8>> {
    let path = logo_cache_path(slug)?;
    let bytes = fs::read(path).ok()?;
    is_valid_svg(&bytes).then_some(bytes)
}

fn write_cached_logo(slug: &str, bytes: &[u8]) {
    let Some(path) = logo_cache_path(slug) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, bytes);
}

fn is_recent_logo_miss(slug: &str) -> bool {
    let cache = LOGO_MISS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = cache.lock() else {
        return false;
    };
    if let Some(ts) = guard.get(slug) {
        if ts.elapsed() < LOGO_MISS_TTL {
            return true;
        }
        guard.remove(slug);
    }
    false
}

fn mark_logo_miss(slug: &str) {
    let cache = LOGO_MISS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 256 {
            guard.retain(|_, ts| ts.elapsed() < LOGO_MISS_TTL);
        }
        guard.insert(slug.to_owned(), Instant::now());
    }
}

fn svg_response(bytes: Vec<u8>) -> Response<Body> {
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("image/svg+xml; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    response
}

async fn build_about_payload(
    service: &ControlService,
    update: Option<crate::cursor::services::app_update::AvailableAppUpdate>,
    checked: bool,
) -> Result<BridgeAboutResponse> {
    let version = service.app_version().to_owned();
    let console_url = resolve_console_url(service).await;
    let proxy_url = service
        .cursor_harness()
        .proxy_port()
        .await
        .map(|port| format!("http://127.0.0.1:{port}"));
    let runtime_enabled = service
        .store()
        .cursor_runtime_settings()
        .await
        .map(|cfg| cfg.local_loop_enabled)
        .unwrap_or(true);
    let runtime_mode = if runtime_enabled {
        "RunInference"
    } else {
        "StreamUnifiedChat"
    };
    let models = service.store().models().await.unwrap_or_default();
    let enabled_models = models.len();

    let providers = service.provider_connections().await.unwrap_or_default();
    let mut gateways = Vec::new();
    for provider in &providers {
        let label = if magpie::is_magpie_provider(provider) {
            magpie::MAGPIE_PROVIDER_NAME.to_owned()
        } else if cpamc::is_cpamc_provider(provider) {
            cpamc::DEFAULT_CPAMC_NAME.to_owned()
        } else {
            provider.name.trim().to_owned()
        };
        if !label.is_empty()
            && !gateways
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&label))
        {
            gateways.push(label);
        }
    }

    let update_state = match update {
        Some(avail) => BridgeUpdateState {
            available: true,
            checked: true,
            latest_version: Some(avail.latest_version),
            release_url: Some(avail.release_url),
        },
        None => BridgeUpdateState {
            available: false,
            checked,
            latest_version: None,
            release_url: None,
        },
    };

    let mut lines = vec![
        format!("PrismGate Version: {version}"),
        format!("PrismGate Runtime: {runtime_mode}"),
        format!("PrismGate Console: {console_url}"),
    ];
    if let Some(ref proxy) = proxy_url {
        lines.push(format!("PrismGate Proxy: {proxy}"));
    }
    lines.push(format!("PrismGate Models: {enabled_models}"));
    if !gateways.is_empty() {
        lines.push(format!("PrismGate Gateways: {}", gateways.join(", ")));
    }
    if let Some(ref latest) = update_state.latest_version {
        lines.push(format!("PrismGate Latest Release: {latest}"));
    }

    Ok(BridgeAboutResponse {
        app_name: "PrismGate",
        version,
        console_url,
        proxy_url,
        runtime_mode,
        enabled_models,
        gateways,
        update: update_state,
        copy_block: lines.join("\n"),
    })
}

async fn resolve_console_url(service: &ControlService) -> String {
    if let Some(addr) = service.cursor_harness().backend_addr() {
        return format!("http://{addr}/__byok-api__/");
    }
    let port = service
        .store()
        .port_settings()
        .await
        .map(|ports| ports.service_port)
        .unwrap_or(61017);
    format!("http://127.0.0.1:{port}/__byok-api__/")
}
